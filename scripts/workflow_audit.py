#!/usr/bin/env python3
"""Correlated Workflow telemetry with configurable user-prompt collection."""
from __future__ import annotations
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import time
import shlex
import sqlite3
import subprocess
import sys
import uuid
from audit_transport import ROOT, emit, enabled, flush, local_db
import hook_input
import workflow_todos as todos
from run_paths import current_file, session_id


def now() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="microseconds").replace("+00:00", "Z")


def context_db() -> sqlite3.Connection:
    db = local_db(Path(os.environ.get("HARNESS_WORKFLOW_STATE", ROOT / ".harness-db/workflow-state.sqlite")), timeout=3)
    db.execute("CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY, context TEXT NOT NULL)")
    return db


def record(kind: str, sid: str, context: dict, /, **facts) -> None:
    payload = {"schema_version": 1, "session_id": sid, "occurred_at": now(), **facts}
    if context.get("task_id"):
        payload["task_id"] = context["task_id"]
    if context.get("active_todo_id") and "todo_id" not in payload:
        payload["todo_id"] = context["active_todo_id"]
    if context.get("request_id"):
        payload["request_id"] = context["request_id"]
    emit("workflow." + kind, payload, flush_now=False)


def load(db: sqlite3.Connection, sid: str) -> dict:
    row = db.execute("SELECT context FROM sessions WHERE id=?", (sid,)).fetchone()
    return json.loads(row[0]) if row else {}


def save(db: sqlite3.Connection, sid: str, context: dict) -> None:
    db.execute("INSERT OR REPLACE INTO sessions VALUES (?,?)", (sid, json.dumps(context)))


def ensure_session(sid: str, context: dict) -> None:
    if not context.get("started"):
        record("session_started", sid, {}, status="running", source="local")
        context["started"] = True
    if not context.get("task_id"):
        context["task_id"] = str(uuid.uuid4())
        record("task_started", sid, context, name="Session work", description="Task summary has not been supplied.", status="running")


FENCE_OPEN = "<<<TASK-MANAGER-UNTRUSTED"
FENCE_CLOSE = "<<<END-TASK-MANAGER-UNTRUSTED>>>"


def withhold_task_text(text: str, clean=None) -> str:
    """Replace every fenced task-manager region with its digest and size, so item text
    never reaches an audit event. The digest and size come from the text actually found,
    not from the fence header; a fence with no closing line withholds the rest of the text.
    A closing line with no opening before it (a fragment of a packet: a tail, an offset
    read, a cut tool result) withholds everything from the start of the text, or from the
    end of the previous region, through that closing line.
    Call it on whole text, before any chunking or truncation. `clean` is applied to the
    text outside fences only, so redaction cannot mangle the digest."""
    clean = clean or (lambda part: part)
    if not isinstance(text, str) or (FENCE_OPEN not in text and FENCE_CLOSE not in text):
        return clean(text) if isinstance(text, str) else text

    def placeholder(body: str, closed: bool) -> str:
        body = body[1:] if body.startswith("\n") else body
        body = body[:-1] if closed and body.endswith("\n") else body
        raw = body.encode(errors="replace")
        return "[task-manager text withheld sha256=" + hashlib.sha256(raw).hexdigest() + " bytes=" + str(len(raw)) + "]"

    out, position = [], 0
    while True:
        start = text.find(FENCE_OPEN, position)
        orphan = text.find(FENCE_CLOSE, position, None if start < 0 else start + len(FENCE_CLOSE))
        if orphan >= 0:
            # The opening line is missing: everything before this closing line is item text.
            out.append(placeholder(text[position:orphan], True))
            position = orphan + len(FENCE_CLOSE)
            continue
        if start < 0:
            out.append(clean(text[position:]))
            break
        out.append(clean(text[position:start]))
        inner = start + len(FENCE_OPEN)
        # The header ends at the first >>> on its own line; a damaged header withholds from the marker on.
        header = re.match(r"[^\n<>]{0,200}>>>", text[inner:])
        if header:
            inner += header.end()
        end = text.find(FENCE_CLOSE, inner)
        out.append(placeholder(text[inner:] if end < 0 else text[inner:end], end >= 0))
        if end < 0:
            break
        position = end + len(FENCE_CLOSE)
    return "".join(out)


def short_label(value: str) -> str:
    return " ".join(withhold_task_text(value).split()[:5])


def runtime_metadata(sid: str, context: dict, payload: dict | None = None, agent: str | None = None) -> None:
    payload = payload or {}
    facts = {}
    cwd = payload.get("cwd")
    if isinstance(cwd, str) and Path(cwd).is_absolute() and len(cwd.encode()) <= 2000:
        facts["cwd"] = cwd
    actor = agent or payload.get("agent")
    if actor in ("codex", "Codex"):
        facts["agent"] = "Codex"
    elif actor in ("claude-code", "Claude Code"):
        facts["agent"] = "Claude Code"
    elif actor in ("cursor", "Cursor"):
        facts["agent"] = "Cursor"
    model = payload.get("model")
    if isinstance(model, str) and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._:/-]{0,199}", model):
        facts["model"] = model
    # Recover only runtime metadata from this exact session's native record.
    candidate = payload.get("transcript_path") or context.get("transcript_path")
    if not context.get("metadata_checked_at") or time.time() - context.get("metadata_checked_at", 0) > 10 or payload.get("hook_event_name") in ("SessionStart", "UserPromptSubmit"):
        override = os.environ.get("HARNESS_NATIVE_SESSION_STATE")
        states = [Path(override)] if override else sorted((Path.home() / ".codex").glob("state_*.sqlite"), reverse=True)
        for state in states:
            try:
                with sqlite3.connect(state.resolve().as_uri() + "?mode=ro", uri=True, timeout=0.1) as native_db:
                    columns = {row[1] for row in native_db.execute("PRAGMA table_info(threads)")}
                    fields = [key for key in ("name", "title", "model", "rollout_path", "cwd") if key in columns]
                    if not fields or "id" not in columns:
                        continue
                    row = native_db.execute("SELECT " + ",".join(fields) + " FROM threads WHERE id=?", (sid,)).fetchone()
                    if row:
                        values = dict(zip(fields, row))
                        facts.setdefault("agent", "Codex")
                        title = values.get("name") or values.get("title")
                        if isinstance(title, str) and title.strip():
                            facts["session_name"] = short_label(title)[:2000]
                        native_cwd = values.get("cwd")
                        if isinstance(native_cwd, str) and Path(native_cwd).is_absolute() and len(native_cwd.encode()) <= 2000:
                            facts.setdefault("cwd", native_cwd)
                        native_model = values.get("model")
                        if isinstance(native_model, str) and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._:/-]{0,199}", native_model):
                            facts.setdefault("model", native_model)
                        candidate = candidate or values.get("rollout_path")
                        break
            except (OSError, sqlite3.Error, ValueError):
                continue
    if not candidate and re.fullmatch(r"[A-Za-z0-9-]{1,256}", sid):
        paths = list((Path.home() / ".codex/sessions").glob("*/*/*/*" + sid + ".jsonl"))
        paths += list((Path.home() / ".claude/projects").glob("*/" + sid + ".jsonl"))
        candidate = str(paths[0]) if len(paths) == 1 else None
    if candidate and (not context.get("model") or payload.get("hook_event_name") in ("SessionStart", "UserPromptSubmit") or time.time() - context.get("metadata_checked_at", 0) > 10):
        try:
            path = Path(candidate)
            with path.open("rb") as stream:
                head = stream.read(65536)
                stream.seek(0, 2)
                size = stream.tell()
                start = max(len(head), size - 1_000_000)
                stream.seek(start)
                tail = stream.read(1_000_000)
            lines = head.splitlines() + (tail.splitlines()[1:] if start < size else [])
            records = []
            for line in lines:
                try:
                    entry = json.loads(line)
                    if isinstance(entry, dict):
                        records.append(entry)
                except (ValueError, UnicodeError):
                    pass
            native = next((r for r in records if r.get("type") == "session_meta" and r.get("payload", {}).get("id") == sid), None)
            matched = native is not None or any(r.get("sessionId") == sid for r in records)
            if matched:
                context["transcript_path"] = str(path)
                facts.setdefault("agent", "Codex" if native else "Claude Code")
                for entry in records:
                    entry_cwd = entry.get("payload", {}).get("cwd") if native and entry.get("type") in ("session_meta", "turn_context") else entry.get("cwd") if not native and entry.get("sessionId") == sid else None
                    if isinstance(entry_cwd, str) and Path(entry_cwd).is_absolute() and len(entry_cwd.encode()) <= 2000 and "cwd" not in payload:
                        facts["cwd"] = entry_cwd
                    value = None
                    if native and entry.get("type") == "turn_context":
                        value = entry.get("payload", {}).get("model")
                    elif not native and entry.get("sessionId") == sid and entry.get("type") == "assistant":
                        value = entry.get("message", {}).get("model")
                    if isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._:/-]{0,199}", value):
                        facts["model"] = value
                    title = entry.get("aiTitle") if entry.get("type") == "ai-title" else None
                    if isinstance(title, str) and title.strip():
                        facts["session_name"] = short_label(title)[:2000]
                # A model supplied by the hook describes the active call most precisely.
                if isinstance(model, str) and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._:/-]{0,199}", model):
                    facts["model"] = model
            context["metadata_checked_at"] = time.time()
        except (OSError, ValueError, TypeError, AttributeError):
            pass
    changed = {key: value for key, value in facts.items() if context.get(key) != value}
    if changed:
        record("session_updated", sid, {}, **changed)
        context.update(changed)
    herdr_metadata(sid, context, payload)


# Secrets that commonly appear in commands: key=value pairs, auth headers,
# credentials in URLs and long opaque tokens. Matches are replaced, not dropped,
# so the label still shows the shape of the command.
SECRET_PATTERNS = (
    (re.compile(r"(?i)\b(bearer|basic|token)\s+[A-Za-z0-9._~+/=-]{8,}"), r"\1 ***"),
    (re.compile(r"(?i)\b([\w.-]*(?:key|token|secret|passw(?:or)?d|pwd|auth|credential|cookie|session)[\w.-]*)(\s*[=:]\s*)(\"[^\"]*\"|'[^']*'|\$\([^)]*\)|[^\s;&|]+)"), r"\1\2***"),
    (re.compile(r"(?i)(?<!\S)(-u|-p|--user|--pass\w*|--[\w-]*(?:token|secret|key|auth)[\w-]*)(\s+)(\"[^\"]*\"|'[^']*'|[^\s;&|]+)"), r"\1\2***"),
    (re.compile(r"://[^/\s:@]+:[^/\s@]+@"), "://***@"),
    (re.compile(r"\b(?:sk|pk|rk|ghp|gho|ghs|ghu|github_pat|xox[abprs]|AKIA|ASIA|glpat|npm)[-_][A-Za-z0-9_-]{8,}"), "***"),
    (re.compile(r"\b(?=[A-Za-z0-9+/_=-]*\d)(?=[A-Za-z0-9+/_=-]*[A-Za-z])[A-Za-z0-9+/_=-]{32,}\b"), "***"),
)


def redact(text: str) -> str:
    for pattern, replacement in SECRET_PATTERNS:
        text = pattern.sub(replacement, text)
    return text


def tool_label(tool: str, tool_input) -> str | None:
    """A short, redacted line saying what a tool call did: the agent's own
    description of a command, otherwise the command itself, or the file name
    (never the folder) for file tools. File contents and patches are never kept."""
    if not isinstance(tool_input, dict):
        return None
    text = lambda key: tool_input.get(key) if isinstance(tool_input.get(key), str) else ""
    label = ""
    if tool in SHELL_TOOLS:
        command = tool_input.get("command", tool_input.get("cmd"))
        if isinstance(command, list):
            command = " ".join(str(part) for part in command)
        label = text("description") or (command if isinstance(command, str) else "")
    elif tool in ("Read", "Write", "Edit", "MultiEdit", "NotebookEdit", "view_image"):
        path = text("file_path") or text("notebook_path") or text("path")
        label = os.path.basename(path.rstrip("/"))
    elif tool == "apply_patch":
        patch = text("input") or text("patch")
        names = re.findall(r"^\*\*\* (?:Add|Update|Delete) File: (.+)$", patch, re.M)
        label = ", ".join(dict.fromkeys(os.path.basename(name.strip()) for name in names))
    elif tool in ("Grep", "Glob"):
        label = text("pattern")
    elif tool in ("Agent", "Task"):
        label = text("description")
    label = " ".join(withhold_task_text(label, redact).split())
    return label[:157] + "..." if len(label) > 160 else label or None


TOUCH_TOOLS = ("Read", "Write", "Edit", "MultiEdit", "NotebookEdit")
TOUCH_LIMIT = 5000


def touched_files(db: sqlite3.Connection, sid: str, tool: str, tool_input, cwd) -> None:
    """Remember the files a session reads or edits (absolute paths) for the architecture focus view.
    Local only: never emitted to an audit event, and never allowed to break the hook."""
    try:
        if not isinstance(tool_input, dict):
            return
        paths = []
        if tool in TOUCH_TOOLS:
            for key in ("file_path", "notebook_path", "path"):
                if isinstance(tool_input.get(key), str) and tool_input[key]:
                    paths.append(tool_input[key])
                    break
        elif tool == "apply_patch":
            patch = tool_input.get("input") or tool_input.get("patch") or ""
            if isinstance(patch, str):
                paths = [n.strip() for n in re.findall(r"^\*\*\* (?:Add|Update|Delete) File: (.+)$", patch, re.M)]
        else:
            return
        base = cwd if isinstance(cwd, str) and os.path.isabs(cwd) else os.getcwd()
        db.execute("CREATE TABLE IF NOT EXISTS touched_files (session_id TEXT NOT NULL, path TEXT NOT NULL, tool TEXT, at TEXT, PRIMARY KEY (session_id, path))")
        count = db.execute("SELECT COUNT(*) FROM touched_files WHERE session_id=?", (sid,)).fetchone()[0]
        for path in paths:
            if count >= TOUCH_LIMIT:
                break
            full = os.path.normpath(os.path.join(base, path))
            if db.execute("INSERT OR IGNORE INTO touched_files VALUES (?,?,?,?)", (sid, full, tool, now())).rowcount:
                count += 1
    except Exception:  # noqa: BLE001
        pass


SHELL_TOOLS = ("Bash", "shell", "exec_command", "local_shell", "container.exec", "BashOutput")
COMMAND_LIMIT = 1900


def tool_command(tool: str, tool_input) -> str | None:
    """The redacted shell command itself, so a failed call shows exactly what ran
    even when the label is the agent's description. Kept under the service's
    2000-byte field limit; output is never recorded."""
    if tool not in SHELL_TOOLS or not isinstance(tool_input, dict):
        return None
    command = tool_input.get("command", tool_input.get("cmd"))
    if isinstance(command, list):
        command = shlex.join(str(part) for part in command)
    if not isinstance(command, str) or not command.strip():
        return None
    command = withhold_task_text(command.strip(), redact)
    if len(command.encode()) > COMMAND_LIMIT:
        command = command.encode()[:COMMAND_LIMIT - 3].decode(errors="ignore") + "..."
    return command


def herdr_metadata(sid: str, context: dict, payload: dict) -> None:
    # Read the Herdr tab label at start and on each prompt so renames show up.
    tab_id = os.environ.get("HERDR_TAB_ID", "")
    if not re.fullmatch(r"[A-Za-z0-9:_-]{1,64}", tab_id):
        return
    if context.get("herdr_tab") and payload.get("hook_event_name") not in ("SessionStart", "UserPromptSubmit"):
        return
    try:
        result = subprocess.run([os.environ.get("HERDR_BIN_PATH") or "herdr", "tab", "get", tab_id],
            capture_output=True, text=True, timeout=1, check=False)
        label = json.loads(result.stdout)["result"]["tab"]["label"]
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError):
        return
    if not isinstance(label, str) or not label.strip():
        return
    label = " ".join(withhold_task_text(label).split())[:200]
    # A separate event keeps other metadata accepted by servers that predate this field.
    if context.get("herdr_tab") != label:
        record("session_updated", sid, {}, herdr_tab=label)
        context["herdr_tab"] = label


def check_record(sid: str, context: dict, kind: str, path: Path) -> None:
    raw = path.read_text()
    digest = hashlib.sha256(raw.encode()).hexdigest()
    key = "check:" + kind + ":" + str(path)
    if context.get(key) == digest:
        return
    facts = dict(line.split("=", 1) for line in raw.splitlines() if "=" in line)
    exit_code = int(facts["EXIT"])
    record(kind if kind == "review" else "verification", sid, context,
           check=kind, exit_code=exit_code, outcome="passed" if exit_code == 0 else "failed",
           **{k.lower(): int(facts[k]) for k in ("RAN", "SKIPPED", "FAILURES") if facts.get(k, "").isdigit()})
    context[key] = digest
    context.setdefault("checks", {})[kind] = {"exit_code":exit_code,"failures":int(facts.get("FAILURES", "0")),"at":facts.get("RECORD_AT", ""),
                                              "tree":facts.get("TREE_HASH", ""),"project":facts.get("PROJECT_ROOT", "")}


def chunk_text(text: str, limit: int = 2000) -> list[str]:
    # UTF-8 chunks preserve long text without truncation or oversized events.
    chunks, chunk, size = [], [], 0
    for char in text:
        width = len(char.encode())
        if size + width > limit:
            chunks.append("".join(chunk))
            chunk, size = [], 0
        chunk.append(char)
        size += width
    if chunk:
        chunks.append("".join(chunk))
    return chunks


CONTEXT_ENTRY_BYTES = 16000
CONTEXT_TURN_ENTRIES = 500
CONTEXT_READ_BYTES = 4_000_000
DATA_URI = re.compile(r"data:[\w./+-]+;base64,[A-Za-z0-9+/=]{64,}")


def _flat(value) -> str:
    if isinstance(value, str):
        return value
    if isinstance(value, list):
        return "\n".join(part for part in (_flat(item) for item in value) if part)
    if isinstance(value, dict):
        if value.get("type") in ("image", "input_image", "output_image"):
            return "[image omitted]"
        for key in ("text", "content", "output"):
            if key in value:
                return _flat(value[key])
        return json.dumps(value, ensure_ascii=False, default=str)
    return "" if value is None else str(value)


def log_parts(entry: dict) -> list[tuple[str, str, str, dict]]:
    """(role, kind, text, usage) for each piece of one session-log line; unknown shapes give none."""
    kind = entry.get("type")
    if kind in ("user", "assistant", "system") and not isinstance(entry.get("payload"), dict):
        message = entry.get("message")
        content = message.get("content") if isinstance(message, dict) else entry.get("content")
        usage = message.get("usage") if isinstance(message, dict) and isinstance(message.get("usage"), dict) else {}
        if isinstance(content, str):
            return [(kind, "other" if kind == "system" else "text", content, usage)]
        parts = []
        for block in content if isinstance(content, list) else []:
            if not isinstance(block, dict):
                continue
            btype = block.get("type")
            if btype == "text":
                parts.append((kind, "text", _flat(block.get("text")), usage))
            elif btype == "thinking":
                parts.append((kind, "thinking", _flat(block.get("thinking")), usage))
            elif btype == "tool_use":
                parts.append((kind, "tool_use", str(block.get("name", "")) + " " + _flat(block.get("input")), usage))
            elif btype == "tool_result":
                parts.append(("tool", "tool_result", _flat(block.get("content")), usage))
            elif btype in ("image", "document"):
                parts.append((kind, "other", "[" + btype + " omitted]", usage))
        return parts
    payload = entry.get("payload")
    if kind == "response_item" and isinstance(payload, dict):
        ptype = payload.get("type")
        if ptype == "message":
            role = payload.get("role")
            if role == "developer":
                return [("system", "instruction", _flat(payload.get("content")), {})]
            return [(role if role in ("user", "assistant", "system") else "other", "text", _flat(payload.get("content")), {})] if role in ("user", "assistant", "system") else []
        if ptype == "reasoning":
            return [("assistant", "thinking", _flat(payload.get("summary")), {})]
        if ptype in ("function_call", "custom_tool_call", "local_shell_call"):
            return [("assistant", "tool_use", str(payload.get("name", "")) + " " + _flat(payload.get("arguments", payload.get("input", payload.get("action")))), {})]
        if ptype in ("function_call_output", "custom_tool_call_output"):
            return [("tool", "tool_result", _flat(payload.get("output")), {})]
        if isinstance(ptype, str):
            return [("system", "other", _flat(payload), {})]
    return []


def capture_context(sid: str, context: dict, payload: dict) -> None:
    """On Stop, record the session-log lines added since the previous turn. Reads only the
    new bytes, complete lines only, and never raises into the hook."""
    if not enabled("workflow.context_recorded"):
        return
    candidate = payload.get("transcript_path") or context.get("transcript_path")
    if not isinstance(candidate, str) or not candidate:
        return
    try:
        with open(candidate, "rb") as stream:
            size = os.fstat(stream.fileno()).st_size
            offset = context.get("context_offset", 0)
            offset = offset if type(offset) is int and 0 <= offset <= size else 0
            skipped = size - offset > CONTEXT_READ_BYTES
            if skipped:
                offset = size - CONTEXT_READ_BYTES
            stream.seek(offset)
            data = stream.read(CONTEXT_READ_BYTES + 1)[:size - offset]
    except OSError:
        return
    end = data.rfind(b"\n") + 1
    lines = data[:end].split(b"\n")
    if skipped and lines:
        lines = lines[1:]
    context["context_offset"] = offset + end
    prompt_id = context.get("prompt_id")
    if not prompt_id:
        prompt_id = context["prompt_id"] = str(uuid.uuid4())
    index = 0
    for line in lines:
        if index >= CONTEXT_TURN_ENTRIES:
            break
        try:
            entry = json.loads(line)
            parts = log_parts(entry) if isinstance(entry, dict) else []
        except (ValueError, UnicodeError, AttributeError, TypeError):
            continue
        for role, kind, text, usage in parts:
            if index >= CONTEXT_TURN_ENTRIES:
                break
            text = withhold_task_text(text, lambda part: redact(DATA_URI.sub("[image data omitted]", part)))
            if not text.strip():
                continue
            full = len(text.encode())
            facts = {"truncated": full > CONTEXT_ENTRY_BYTES}
            if facts["truncated"]:
                facts["sha256"] = hashlib.sha256(text.encode()).hexdigest()
                text = text.encode()[:CONTEXT_ENTRY_BYTES].decode(errors="ignore")
            tokens = {"input_tokens": "input_tokens", "output_tokens": "output_tokens",
                      "cache_read_tokens": "cache_read_input_tokens", "cache_creation_tokens": "cache_creation_input_tokens"}
            entry_id, chunks = str(uuid.uuid4()), chunk_text(text)
            for part, chunk in enumerate(chunks):
                extra = {name: usage[key] for name, key in tokens.items() if part == 0 and role == "assistant" and type(usage.get(key)) is int} if usage else {}
                record("context_recorded", sid, context, prompt_id=prompt_id, entry_id=entry_id, entry_index=index,
                       role=role, kind=kind, part_index=part, part_count=len(chunks), text=chunk,
                       entry_bytes=full, **facts, **extra)
            index += 1


def hook(agent: str | None = None) -> int:
    # Cap hook input in memory; persist only the fields enabled by collection policy.
    try:
        raw = hook_input.read()
    except ValueError:
        return 0
    payload = json.loads(raw or "{}")
    for line in collect(payload, agent):
        print(line)
    # The service delivery worker drains the queue; hook latency stays local.
    return 0


DENIAL_LIMIT = 1900


def denial_reason(reasons) -> str | None:
    """Why the harness refused a call, redacted and kept under the service's field limit."""
    text = "\n".join(r.strip() for r in reasons if isinstance(r, str) and r.strip())
    text = withhold_task_text(text, redact).strip()
    if not text:
        return None
    if len(text.encode()) > DENIAL_LIMIT:
        text = text.encode()[:DENIAL_LIMIT - 3].decode(errors="ignore") + "..."
    return text


def collect(payload: dict, agent: str | None = None, *, env_file: bool = True, denied: list | None = None) -> list[str]:
    """Record one hook event; returns the lines meant for the agent (the SessionStart banner).
    env_file=False leaves CLAUDE_ENV_FILE to the caller (the hook dispatcher writes it).
    denied lists the reasons a PreToolUse call was refused: it is recorded as tool_denied,
    not tool_started, and nothing about the call is kept as pending."""
    lines: list[str] = []
    sid = session_id(payload.get("session_id"))
    if not sid or not enabled("workflow.session_started"):
        return lines
    event = payload.get("hook_event_name")
    if event not in ("SessionStart", "SessionEnd", "UserPromptSubmit", "Stop", "PreToolUse", "PostToolUse", "PostToolUseFailure"):
        return lines
    with context_db() as db:
        db.execute("BEGIN IMMEDIATE")
        context = load(db, sid)
        was_started = context.get("started")
        ensure_session(sid, context)
        runtime_metadata(sid, context, payload, agent)
        if event == "SessionStart":
            if was_started:
                source = payload.get("source")
                source = source if source in ("startup", "resume", "clear", "compact") else "resume"
                record("session_started", sid, {}, status="running", source=source)
            # The native environment file binds child harness commands to this session.
            path = os.environ.get("CLAUDE_ENV_FILE") if env_file else None
            if path:
                with open(path, "a") as output:
                    output.write("\nexport HARNESS_SESSION_ID=" + shlex.quote(sid) + "\n")
            lines.append(f"Workflow audit on for session {sid} (prompt collection "
                  f"{'on' if enabled('workflow.prompt_recorded') else 'off'}). Before editing: "
                  f"{ROOT}/scripts/harness workflow todo plan --items JSON --reason TEXT, then todo update "
                  "--status in_progress; reads, harness commands, verify and review need no todo. "
                  "Commands: docs/setup.md, section Audited todo enforcement.")
        elif event == "UserPromptSubmit":
            prompt = payload.get("prompt")
            if isinstance(prompt, str) and prompt.strip():
                # The id is kept even when prompt storage is off: context records of the turn carry it.
                prompt_id = context["prompt_id"] = str(uuid.uuid4())
                if enabled("workflow.prompt_recorded"):
                    chunks = chunk_text(withhold_task_text(prompt))
                    for index, text in enumerate(chunks):
                        record("prompt_recorded", sid, context, prompt_id=prompt_id,
                               part_index=index, part_count=len(chunks), text=text)
        elif event == "Stop":
            try:
                capture_context(sid, context, payload)
            except Exception:  # noqa: BLE001
                pass
        elif event == "SessionEnd":
            record("session_ended", sid, {}, status="ended")
        elif event in ("PreToolUse", "PostToolUse", "PostToolUseFailure"):
            tool = payload.get("tool_name")
            call_id = payload.get("tool_use_id", payload.get("tool_call_id"))
            call_id = call_id if isinstance(call_id, str) and 0 < len(call_id.encode()) <= 256 else None
            if isinstance(tool, str) and 0 < len(tool.encode()) <= 200:
                facts = {"tool_name": tool, "source": event}
                if call_id:
                    facts["tool_call_id"] = call_id
                label = tool_label(tool, payload.get("tool_input"))
                command = tool_command(tool, payload.get("tool_input"))
                pending = context.setdefault("pending_tools", {})
                if event == "PreToolUse" and denied is not None:
                    # The call never ran: no touched files, nothing pending.
                    if label:
                        facts["tool_label"] = label
                    if command:
                        facts["tool_command"] = command
                    reason = denial_reason(denied)
                    if reason:
                        facts["reason"] = reason
                    record("tool_denied", sid, context, **facts, outcome="denied")
                elif event == "PreToolUse":
                    touched_files(db, sid, tool, payload.get("tool_input"), payload.get("cwd"))
                    if call_id:
                        pending[call_id] = {"started_at": now(), "clock": time.monotonic(), "task_id": context["task_id"], "todo_id": context.get("active_todo_id"), "tool_name": tool, "label": label, "command": command}
                        # Bound state when a runtime never emits completion hooks.
                        while len(pending) > 1000:
                            pending.pop(next(iter(pending)))
                    if label:
                        facts["tool_label"] = label
                    if command:
                        facts["tool_command"] = command
                    record("tool_started", sid, context, **facts, outcome="running")
                else:
                    response = payload.get("tool_response")
                    response = response if isinstance(response, dict) else {}
                    code = response.get("exit_code", response.get("exitCode"))
                    code = code if type(code) is int else None
                    failed = event == "PostToolUseFailure" or response.get("isError") is True or response.get("is_error") is True or (code is not None and code != 0)
                    process = response.get("session_id")
                    active_process = code is None and type(process) is int and not failed
                    result = "failed" if failed else "process_running" if active_process else "succeeded" if code == 0 else "returned"
                    start = pending.pop(call_id, None) if call_id else None
                    binding = context
                    if start and start["tool_name"] == tool:
                        facts["started_at"] = start["started_at"]
                        facts["duration_ms"] = max(0, round((time.monotonic() - start["clock"]) * 1000))
                        binding = {"task_id": start["task_id"]}
                        if start.get("todo_id"):
                            facts["todo_id"] = start["todo_id"]
                        label = label or start.get("label")
                        command = command or start.get("command")
                    if label:
                        facts["tool_label"] = label
                    if command:
                        facts["tool_command"] = command
                    if active_process:
                        facts["process_id"] = str(process)
                    record("tool_failed" if failed else "tool_completed", sid, binding,
                           **facts, exit_code=code, outcome=result)
        save(db, sid, context)
    return lines


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    hook_parser = sub.add_parser("hook")
    hook_parser.add_argument("--agent", choices=("codex", "claude-code"))
    sub.add_parser("refresh-metadata", help="Recover runtime metadata for already observed sessions")
    sub.add_parser("flush")
    gate = sub.add_parser("gate")
    gate.add_argument("--check", choices=("plan", "active", "complete"), required=True)
    todo = sub.add_parser("todo", description=todos.PLAN_HELP, formatter_class=argparse.RawDescriptionHelpFormatter,
                          epilog="Register the plan successfully before updating an item. Questions with only read-only tools use exempt.")
    todo.add_argument("todo_action", choices=("plan", "confirm", "update", "exempt", "show", "context", "waive"))
    todo.add_argument("--items", help="JSON array of todos; see the schema and example above")
    todo.add_argument("--reason")
    todo.add_argument("--id")
    todo.add_argument("--off", action="store_true", help="waive: end the active planning waiver")
    todo.add_argument("--status", choices=sorted(todos.STATUSES))
    todo.add_argument("--evidence")
    todo.add_argument("--action-summary", help="Curated proposed behavior change; no source or private data")
    todo.add_argument("--finding", action="append", default=[], help="What inspected evidence establishes; repeat up to four times")
    todo.add_argument("--gap", action="append", default=[], help="Relevant unresolved prerequisite; repeat up to four times")
    task = sub.add_parser("task", help="Supply a curated name and summary for the current task")
    task.add_argument("--name", required=True)
    task.add_argument("--description", required=True)
    task.add_argument("--new", action="store_true")
    task.add_argument("--parent-task-id")
    decision = sub.add_parser("decision")
    decision.add_argument("--description", required=True)
    decision.add_argument("--option", action="append", required=True)
    decision.add_argument("--selected", required=True)
    outcome = sub.add_parser("outcome")
    outcome.add_argument("--status", choices=("completed", "blocked", "running"), required=True)
    outcome.add_argument("--description", required=True)
    phase = sub.add_parser("phase")
    phase.add_argument("--db-root", type=Path, required=True)
    phase.add_argument("--phase", choices=("plan", "build", "review"), required=True)
    check = sub.add_parser("check")
    check.add_argument("--kind", choices=("verify", "review"), required=True)
    check.add_argument("--record", type=Path, required=True)
    for command in (task, decision, outcome, phase, check, todo, gate):
        command.add_argument("--session-id")
    args = parser.parse_args()
    if args.command == "hook":
        return hook(args.agent)
    if args.command == "flush":
        return 0 if flush() else 1
    if args.command == "refresh-metadata":
        if not enabled("workflow.session_updated"):
            return 0
        with context_db() as db:
            db.execute("BEGIN IMMEDIATE")
            for (observed_sid,) in db.execute("SELECT id FROM sessions").fetchall():
                context = load(db, observed_sid)
                context["metadata_checked_at"] = 0
                runtime_metadata(observed_sid, context)
                save(db, observed_sid, context)
        flush()
        return 0
    sid = session_id(args.session_id)
    if not sid:
        # An agent always has a session; a gate it cannot attribute fails closed.
        # A human at a terminal has no todo plan to check.
        if args.command == "gate" and (os.environ.get("CLAUDECODE") == "1" or os.environ.get("CODEX_SANDBOX")):
            raise ValueError("the todo gate needs this session's ID (HARNESS_SESSION_ID) inside an agent")
        if args.command in ("phase", "check", "gate"):
            return 0
        parser.error("--session-id is required when no native session environment is available")
    # Curated text given on the command line is held to the same rule as captured text.
    for key, value in list(vars(args).items()):
        if key != "session_id" and isinstance(value, str):
            setattr(args, key, withhold_task_text(value))
        elif isinstance(value, list):
            setattr(args, key, [withhold_task_text(item) for item in value])
    for key in ("name", "description", "parent_task_id"):
        value = getattr(args, key, None)
        if value is not None and (not value.strip() or len(value.encode()) > 2000):
            parser.error(key + " must be nonempty and at most 2000 bytes")
    if args.command == "decision":
        if len(args.option) > 20 or any(len(s.encode()) > 200 or not s.strip() for s in args.option) or args.selected not in args.option:
            parser.error("selected option must be one of up to 20 short, nonempty options")
    if args.command == "todo" and ((args.todo_action == "plan" and not args.items) or (args.todo_action == "update" and (not args.id or not args.status))):
        parser.error("plan needs --items; update needs --id and --status")
    with context_db() as db:
        db.execute("BEGIN IMMEDIATE")
        context = load(db, sid)
        ensure_session(sid, context)
        runtime_metadata(sid, context)
        if args.command == "todo":
            todos.handle(args, sid, context, record)
        elif args.command == "gate":
            if args.check == "complete": todos.assert_complete(context)
            else: todos.assert_plan(context, active=args.check == "active")
        elif args.command == "task":
            if args.new:
                if todos.unresolved(context) and context.get("task_status") != "blocked":
                    raise ValueError("Resolve the current plan or explicitly record a blocked task before starting another")
                context["task_id"] = str(uuid.uuid4())
                todos.reset_task(context)
            record("task_started" if args.new else "task_updated", sid, context,
                   name=args.name, description=args.description, parent_task_id=args.parent_task_id, status="running")
            # Local curated metadata for bounded routing; never use captured prompts.
            context["task_summary"] = {"name": args.name, "description": args.description}
        elif args.command == "decision":
            record("decision", sid, context, description=args.description, options=args.option, selected=args.selected)
        elif args.command == "outcome":
            if args.status == "completed": todos.assert_complete(context)
            context["task_status"] = args.status
            record("task_completed" if args.status == "completed" else "task_blocked" if args.status == "blocked" else "task_updated",
                   sid, context, status=args.status, outcome=args.description)
        elif args.command == "phase":
            run_id = current_file(args.db_root, sid).read_text().strip()
            state = dict(line.split("=", 1) for line in (args.db_root / "runs" / run_id / "state").read_text().splitlines() if "=" in line)
            record("phase_changed", sid, context, run_id=run_id, phase=args.phase,
                   phase_status=state.get("PHASE_" + args.phase.upper(), "unknown"))
        elif args.command == "check":
            check_record(sid, context, args.kind, args.record)
        save(db, sid, context)
    flush()
    if args.command == "todo" and args.todo_action == "show":
        print(json.dumps({"session_id":sid,"task_id":context["task_id"],"todos":list(context.get("todos",{}).values()),"revision":context.get("plan_revision",0),"confirmed":context.get("confirmed_request")==context.get("request_seq",0)}))
    elif args.command == "todo":
        # One line: the full list is `todo show`, so every update stays cheap to read.
        live = [item for item in context.get("todos", {}).values() if item["status"] != "removed"]
        done = sum(item["status"] == "completed" for item in live)
        detail = f"{args.id} {args.status}; " if args.todo_action == "update" else ""
        ids = "; ids: " + ", ".join(item["id"] for item in live) if args.todo_action == "plan" else ""
        print(f"todo {args.todo_action}: {detail}{done}/{len(live)} complete, active {context.get('active_todo_id') or 'none'}, "
              f"revision {context.get('plan_revision', 0)}{ids}")
        if args.todo_action == "plan":
            try:
                import jev_moments
                advice = jev_moments.plan_first_step(Path(context.get("orchestration_project") or os.getcwd()),
                                                     sid, context, args.reason)
            except Exception:
                advice = None
            if advice:
                print(advice)
    if args.command in ("task", "decision", "outcome"):
        print(json.dumps({"session_id": sid, "task_id": context["task_id"], "recorded": True}))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except todos.TodoValidationError as error:
        print("WORKFLOW TODO: " + str(error), file=sys.stderr)
        sys.exit(1)
    except (OSError, ValueError, sqlite3.Error, KeyError) as error:
        # Audit infrastructure remains advisory; never include raw input in diagnostics.
        # Policy refusals are the harness's own messages and say what to do next.
        if type(error) is ValueError and "gate" in sys.argv:
            print("WORKFLOW GATE: " + str(error), file=sys.stderr)
        else:
            print("WORKFLOW COLLECTION UNAVAILABLE: " + type(error).__name__, file=sys.stderr)
        sys.exit(0 if "hook" in sys.argv or "phase" in sys.argv or "check" in sys.argv else 1)
