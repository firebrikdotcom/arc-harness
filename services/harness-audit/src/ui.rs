//! Browser workbench for the audit database, rendered through the Arc UI host.
//!
//! The pages and JSON API read the same checkpointed reports, with indexed
//! event and selected-session lookups. Templates and the stylesheet are embedded at compile
//! time, so the service needs no working directory or asset build to serve them.

use crate::agents::{self, Action, Agents, Fingerprint, Reply};
use crate::boards::{Boards, Outcome, Query, SessionKey, TargetId};
use crate::owner::{Owner, OwnerCheck};
use crate::reports::{EventFilter, ReportStore};
use crate::routes::read_report;
use crate::summary as grouped;
use actix_session::Session;
use actix_web::http::StatusCode;
use actix_web::{get, post, web, HttpRequest, HttpResponse, Responder};
use arc_web::ui::{
    Breadcrumb, TemplateBundle, TemplateDef, TemplateName, UiContribution, UiHost, UiPage,
};
use arc_web::UiRegistry;
use chrono::{DateTime, Datelike, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use tera::Context;

const ARC_ICON: &[u8] = include_bytes!("../public/arc-favicon.png");

const OMARCHY_ICON: &[u8] = include_bytes!("../public/omarchy-icon.png");

const STYLESHEET: &str = include_str!("../public/styles.css");

/// The architecture board renderer is shared with `harness board export`, so it
/// lives with the board tooling and is embedded from there.
const BOARD_SCRIPT: &str = include_str!("../../../tools/architecture-board/board.js");

const BOARD_STYLESHEET: &str = include_str!("../../../tools/architecture-board/board.css");

/// The board page's own loader and poller.
const BOARD_PAGE_SCRIPT: &str = include_str!("../public/board-page.js");

/// The layout's collapsible navigation rail, from the Arc workbench scaffold.
const WORKBENCH_SCRIPT: &str = include_str!("../public/workbench.js");

const HOST_TEMPLATES: &[TemplateDef] = &[
    TemplateDef {
        name: TemplateName("components/session-directory-live.html"),
        source: include_str!("../resources/views/components/session-directory-live.html"),
    },
    TemplateDef {
        name: TemplateName("components/favicon.html"),
        source: include_str!("../resources/views/components/favicon.html"),
    },
    TemplateDef {
        name: TemplateName("audit/orchestration.html"),
        source: include_str!("../resources/views/audit/orchestration.html"),
    },
    TemplateDef {
        name: TemplateName("components/client-time.html"),
        source: include_str!("../resources/views/components/client-time.html"),
    },
    TemplateDef {
        name: TemplateName("layouts/admin.html"),
        source: include_str!("../resources/views/layouts/admin.html"),
    },
    TemplateDef {
        name: TemplateName("layouts/public.html"),
        source: include_str!("../resources/views/layouts/public.html"),
    },
    TemplateDef {
        name: TemplateName("components/ui.html"),
        source: include_str!("../resources/views/components/ui.html"),
    },
    TemplateDef {
        name: TemplateName("audit/workbench.html"),
        source: include_str!("../resources/views/audit/workbench.html"),
    },
    TemplateDef {
        name: TemplateName("audit/sessions.html"),
        source: include_str!("../resources/views/audit/sessions.html"),
    },
    TemplateDef {
        name: TemplateName("audit/workflow.html"),
        source: include_str!("../resources/views/audit/workflow.html"),
    },
    TemplateDef {
        name: TemplateName("audit/events.html"),
        source: include_str!("../resources/views/audit/events.html"),
    },
    TemplateDef {
        name: TemplateName("audit/projects.html"),
        source: include_str!("../resources/views/audit/projects.html"),
    },
    TemplateDef {
        name: TemplateName("audit/board.html"),
        source: include_str!("../resources/views/audit/board.html"),
    },
    TemplateDef {
        name: TemplateName("audit/session.html"),
        source: include_str!("../resources/views/audit/session.html"),
    },
    TemplateDef {
        name: TemplateName("audit/agents.html"),
        source: include_str!("../resources/views/audit/agents.html"),
    },
    TemplateDef {
        name: TemplateName("audit/partials/prompt-items.html"),
        source: include_str!("../resources/views/audit/partials/prompt-items.html"),
    },
    TemplateDef {
        name: TemplateName("audit/partials/task-items.html"),
        source: include_str!("../resources/views/audit/partials/task-items.html"),
    },
    TemplateDef {
        name: TemplateName("audit/partials/task-detail.html"),
        source: include_str!("../resources/views/audit/partials/task-detail.html"),
    },
    TemplateDef {
        name: TemplateName("audit/partials/todo-item.html"),
        source: include_str!("../resources/views/audit/partials/todo-item.html"),
    },
    TemplateDef {
        name: TemplateName("audit/partials/timeline-items.html"),
        source: include_str!("../resources/views/audit/partials/timeline-items.html"),
    },
    TemplateDef {
        name: TemplateName("audit/partials/turn-context.html"),
        source: include_str!("../resources/views/audit/partials/turn-context.html"),
    },
    TemplateDef {
        name: TemplateName("audit/partials/signal-items.html"),
        source: include_str!("../resources/views/audit/partials/signal-items.html"),
    },
    TemplateDef {
        name: TemplateName("audit/partials/flow.html"),
        source: include_str!("../resources/views/audit/partials/flow.html"),
    },
    TemplateDef {
        name: TemplateName("audit/partials/more.html"),
        source: include_str!("../resources/views/audit/partials/more.html"),
    },
];

/// Session lists open with a few rows and grow on request instead of rendering
/// every prompt, task and event up front.
const FIRST_ROWS: usize = 2;
const MORE_ROWS: usize = 5;
const FIRST_EVENTS: usize = 10;
/// Signal rows are one line each, so the curated timeline opens with more of them.
const FIRST_SIGNAL: usize = 25;
const MORE_EVENTS: usize = 20;
const MAX_PAGE: usize = 100;

/// The flow diagram draws every block at once, so very long sessions keep the latest ones.
const FLOW_MAX: usize = 400;

const RECENT_EVENTS: usize = 25;
const MAX_EVENTS: usize = 500;

pub fn host() -> UiHost {
    UiHost {
        owner: env!("CARGO_PKG_NAME"),
        templates: TemplateBundle {
            templates: HOST_TEMPLATES,
        },
        admin_layout: TemplateName("layouts/admin.html"),
        public_layout: TemplateName("layouts/public.html"),
    }
}

pub fn contribution() -> UiContribution {
    UiContribution {
        owner: env!("CARGO_PKG_NAME"),
        ..UiContribution::default()
    }
}

/// Navigation rendered by the layout. The framework's `admin_navigation` is
/// only shown to an authenticated identity, and this service has no sign-in,
/// so the host supplies its own unauthenticated links.
#[derive(Serialize)]
struct NavItem {
    label: &'static str,
    href: &'static str,
}

const NAVIGATION: &[NavItem] = &[
    NavItem {
        label: "Orchestration",
        href: "/orchestration",
    },
    NavItem {
        label: "Workbench",
        href: "/",
    },
    NavItem {
        label: "Workflow",
        href: "/workflow",
    },
    NavItem {
        label: "Events",
        href: "/events",
    },
    NavItem {
        label: "Architecture",
        href: "/projects",
    },
    NavItem {
        label: "Agents",
        href: "/agents",
    },
    NavItem {
        label: "Task Managers",
        href: "/tasks",
    },
];

#[derive(Debug, Default, Deserialize)]
pub struct WorkbenchQuery {
    #[serde(default)]
    include_fixtures: bool,
    offset: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
pub struct EventsQuery {
    #[serde(rename = "type")]
    event_type: Option<String>,
    limit: Option<usize>,
}

pub(crate) async fn render(
    registry: &UiRegistry,
    request: &HttpRequest,
    session: &Session,
    template: &'static str,
    title: &str,
    mut context: Context,
    breadcrumbs: Vec<Breadcrumb>,
) -> HttpResponse {
    decorate(&mut context, title);
    context.insert("client_timezone", &client_timezone(request).name());
    registry.render(
        UiPage {
            template: TemplateName(template),
            title: title.into(),
            context,
            status: StatusCode::OK,
            breadcrumbs,
        },
        request,
        session,
    )
}

/// Everything the host layout needs beyond what `UiRegistry::render` injects.
/// `UiPage::new` would insert `title`, but the page is built directly so the
/// status and breadcrumbs can be set in one place; keep the two in step here.
fn decorate(context: &mut Context, title: &str) {
    context.insert("title", title);
    // `app_name` is reserved by the registry and falls back to the framework
    // crate's name when APP_NAME is unset, so the layout shows this instead.
    context.insert("service_name", "Harness audit");
    context.insert("local_navigation", NAVIGATION);
    context.insert("app_version", env!("CARGO_PKG_VERSION"));
}

fn client_timezone(request: &HttpRequest) -> Tz {
    request
        .cookie("audit_timezone")
        .and_then(|cookie| cookie.value().parse().ok())
        .unwrap_or(chrono_tz::UTC)
}

fn local_activity_date(value: &str, timezone: Tz) -> String {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|date| date.with_timezone(&timezone).format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

fn local_confidence_days(
    rows: &[Value],
    include_fixtures: bool,
    timezone: Tz,
) -> Vec<grouped::DailyConfidence> {
    let mut calendar_rows = rows.to_vec();
    // Shift checkpoint calendar coordinates only. Outcome ordering retains its original instants.
    for row in &mut calendar_rows {
        if row["event_type"] != "jev.checkpoint" {
            continue;
        }
        if let Some(date) = row["recorded_at_us"]
            .as_i64()
            .and_then(DateTime::<Utc>::from_timestamp_micros)
        {
            row["recorded_at_us"] = json!(date
                .with_timezone(&timezone)
                .naive_local()
                .and_utc()
                .timestamp_micros());
        }
    }
    grouped::daily_checkpoint_confidence(&calendar_rows, include_fixtures)
}

fn unavailable(error: impl std::fmt::Display) -> HttpResponse {
    HttpResponse::ServiceUnavailable()
        .content_type("text/plain; charset=utf-8")
        .body(format!("The audit database could not be read: {error}"))
}

fn text(payload: &Value, key: &str) -> Option<String> {
    payload.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// Compact, template-friendly view of one projected event row.
pub fn event_row(row: &Value) -> Value {
    let payload = row.get("payload").cloned().unwrap_or(Value::Null);
    let recorded_at_us = row.get("recorded_at_us").and_then(Value::as_i64);
    // Routes carry both the shadow `recommendation` (always the default path)
    // and what Jev actually answered; outcomes carry the action taken instead.
    let recommendation = if row.get("event_type").and_then(Value::as_str) == Some("jev.route") {
        text(&payload, "observed_recommendation").or_else(|| text(&payload, "recommendation"))
    } else {
        text(&payload, "recommendation")
            .or_else(|| text(&payload, "observed_recommendation"))
            .or_else(|| text(&payload, "action_taken"))
    };
    json!({
        "id": row.get("id"),
        "event_type": row.get("event_type"),
        "recorded_at": recorded_at_us.map(format_timestamp),
        "recorded_at_us": recorded_at_us,
        "call_id": text(&payload, "call_id"),
        "family": text(&payload, "family"),
        "interaction_origin": text(&payload, "interaction_origin"),
        "interaction_label": grouped::origin_label(payload.get("interaction_origin").and_then(Value::as_str)),
        "context_version": text(&payload, "context_version"),
        "question_version": text(&payload, "question_version"),
        "baseline_action": text(&payload, "baseline_action"),
        "recommendation": recommendation,
        "outcome": text(&payload, "outcome"),
        "confidence": grouped::recommendation_confidence(&payload),
        "latency_ms": payload.get("jev_latency_ms").and_then(Value::as_i64),
    })
}

/// `2026-09-29 21:06:25Z` from microseconds since the Unix epoch, without a
/// calendar dependency.
pub fn format_timestamp(micros: i64) -> String {
    let secs = micros.div_euclid(1_000_000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

// Howard Hinnant's days-to-civil algorithm; exact for the proleptic Gregorian calendar.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Headline numbers for the metric grid, derived from the grouped summary so
/// they agree with the table beneath them.
pub fn totals(event_count: usize, checkpoints: &Value) -> Value {
    let groups = checkpoints
        .get("groups")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let sum = |key: &str| -> u64 {
        groups
            .iter()
            .filter_map(|group| group.get(key).and_then(Value::as_u64))
            .sum()
    };
    let (count, labeled, correct) = (sum("count"), sum("labeled"), sum("correct"));
    json!({
        "events": event_count,
        "checkpoints": count,
        "labeled": labeled,
        "unlabeled": count.saturating_sub(labeled),
        "correct": correct,
        "accuracy_percent": (correct * 100 + labeled / 2).checked_div(labeled).unwrap_or(0),
        "excluded_fixtures": checkpoints.get("excluded_fixture_events").and_then(Value::as_u64).unwrap_or(0),
    })
}

// Confidence chart geometry, in SVG user units; the SVG scales to its panel.
const CHART_WIDTH: f64 = 720.0;
const CHART_HEIGHT: f64 = 220.0;
const CHART_LEFT: f64 = 48.0;
const CHART_RIGHT: f64 = 56.0;
const CHART_TOP: f64 = 16.0;
const CHART_BOTTOM: f64 = 32.0;
const MAX_DAY_TICKS: i64 = 10;

fn day_label(day: i64) -> String {
    format_timestamp(day * 86_400_000_000)[..10].to_owned()
}

/// Template-ready geometry for daily mean Jev confidence: one point per sampled
/// day, a path that breaks across days without confidence samples, y
/// gridlines at 0/50/100%, and up to ten evenly spaced day ticks. Coordinates
/// are pre-formatted so the template does no arithmetic.
pub fn confidence_chart(days: &[grouped::DailyConfidence]) -> Value {
    let (Some(first), Some(last)) = (days.first(), days.last()) else {
        return json!({"points": [], "days": []});
    };
    let plot_width = CHART_WIDTH - CHART_LEFT - CHART_RIGHT;
    let plot_height = CHART_HEIGHT - CHART_TOP - CHART_BOTTOM;
    let span = last.day - first.day;
    let x = |day: i64| -> f64 {
        if span == 0 {
            CHART_LEFT + plot_width / 2.0
        } else {
            CHART_LEFT + (day - first.day) as f64 / span as f64 * plot_width
        }
    };
    let y = |fraction: f64| CHART_TOP + (1.0 - fraction) * plot_height;
    let mut path = String::new();
    let mut previous_day: Option<i64> = None;
    let points: Vec<Value> = days
        .iter()
        .map(|point| {
            let (px, py) = (x(point.day), y(point.mean));
            let command = if previous_day == Some(point.day - 1) {
                'L'
            } else {
                'M'
            };
            path.push_str(&format!("{command}{px:.1},{py:.1}"));
            previous_day = Some(point.day);
            json!({
                "x": format!("{px:.1}"),
                "y": format!("{py:.1}"),
                "date": day_label(point.day),
                "samples": point.samples,
                "percent": format!("{:.1}", point.mean * 100.0),
            })
        })
        .collect();
    let gridlines: Vec<Value> = [(1.0, "100%"), (0.5, "50%"), (0.0, "0%")]
        .iter()
        .map(|(fraction, label)| json!({"y": format!("{:.1}", y(*fraction)), "label": label}))
        .collect();
    // A whole number of days between ticks keeps them evenly spaced; the
    // latest day is already named in the panel header when it falls between.
    let step = (span + MAX_DAY_TICKS - 2) / (MAX_DAY_TICKS - 1);
    let ticks: Vec<Value> = (0..=span)
        .step_by(step.max(1) as usize)
        .map(|offset| first.day + offset)
        .map(|day| json!({"x": format!("{:.1}", x(day)), "label": day_label(day)[5..].to_owned()}))
        .collect();
    json!({
        "width": CHART_WIDTH,
        "height": CHART_HEIGHT,
        "plot_left": CHART_LEFT,
        "plot_right": CHART_WIDTH - CHART_RIGHT,
        "axis_y": format!("{:.1}", CHART_HEIGHT - CHART_BOTTOM + 20.0),
        "path": path,
        "points": points,
        "gridlines": gridlines,
        "ticks": ticks,
        "latest": points.last(),
        "days": points.iter().rev().collect::<Vec<_>>(),
    })
}

#[get("/")]
async fn workbench(
    request: HttpRequest,
    session: Session,
    query: web::Query<WorkbenchQuery>,
    store: web::Data<ReportStore>,
    registry: web::Data<UiRegistry>,
) -> impl Responder {
    let include_fixtures = query.include_fixtures;
    let timezone = client_timezone(&request);
    let offset = query.offset.unwrap_or(0);
    let (checkpoints, routes, recent, days, event_count, session_count, all_totals) =
        match read_report(store, move |store| {
            Ok((
                store.groups_page("checkpoint", include_fixtures, offset)?,
                store.groups_page("route", include_fixtures, offset)?,
                store.events(&EventFilter::default(), RECENT_EVENTS)?,
                store.checkpoint_days(include_fixtures, timezone)?,
                store.event_counts()?.values().sum::<usize>(),
                store.session_count()?,
                store.group_totals(include_fixtures)?,
            ))
        })
        .await
        {
            Ok(report) => report,
            Err(error) => return unavailable(error),
        };
    let recent: Vec<Value> = recent.iter().map(event_row).collect();
    let chart = confidence_chart(&days);
    let mut context = Context::new();
    context.insert("totals", &totals(event_count, &all_totals.0));
    context.insert("group_offset", &offset);
    context.insert("group_next", &(offset + 200));
    context.insert("group_previous", &offset.saturating_sub(200));
    context.insert("confidence_chart", &chart);
    context.insert("checkpoints", &checkpoints);
    context.insert("routes", &routes);
    context.insert("usage_labels", &json!({"input_tokens":"Input tokens", "output_tokens":"Output tokens", "tokens":"Total tokens", "cost_usd":"Cost · USD"}));
    context.insert("usage", &all_totals.1);
    context.insert("recent", &recent);
    context.insert("include_fixtures", &query.include_fixtures);
    let settings = match crate::settings::load() {
        Ok(settings) => settings,
        Err(error) => return unavailable(error),
    };
    context.insert("collection_settings", &settings);
    let hook_settings = match crate::settings::load_hooks() {
        Ok(settings) => settings,
        Err(error) => return unavailable(error),
    };
    context.insert("hook_settings", &hook_settings);
    context.insert("workflow_sessions", &session_count);
    render(
        &registry,
        &request,
        &session,
        "audit/workbench.html",
        "Audit workbench",
        context,
        vec![Breadcrumb::current("Workbench")],
    )
    .await
}

#[get("/orchestration")]
async fn orchestration_page(
    request: HttpRequest,
    session: Session,
    query: web::Query<OrchestrationQuery>,
    store: web::Data<ReportStore>,
    registry: web::Data<UiRegistry>,
) -> impl Responder {
    let offset = query.offset.unwrap_or(0);
    let parents_offset = query.parents_offset.unwrap_or(0);
    let selected = query.session_id.clone();
    let (summary, diagram) = match read_report(store, move |store| {
        Ok((
            store.orchestration_page(offset)?,
            store.orchestration_diagram(selected.as_deref(), offset, parents_offset)?,
        ))
    })
    .await
    {
        Ok(report) => report,
        Err(error) => return unavailable(error),
    };
    let mut context = Context::new();
    context.insert("diagram", &diagram);
    context.insert("parents_offset", &parents_offset);
    context.insert("next_parents", &parents_offset.saturating_add(200));
    context.insert("previous_parents", &parents_offset.saturating_sub(200));
    context.insert("orchestration", &summary);
    context.insert("page_offset", &offset);
    context.insert("next_offset", &(offset + 200));
    context.insert("previous_offset", &offset.saturating_sub(200));
    render(
        &registry,
        &request,
        &session,
        "audit/orchestration.html",
        "Orchestration",
        context,
        vec![Breadcrumb::current("Orchestration")],
    )
    .await
}

#[derive(serde::Deserialize, Default)]
struct OrchestrationQuery {
    session_id: Option<String>,
    offset: Option<usize>,
    parents_offset: Option<usize>,
}

#[get("/events")]
async fn event_log(
    request: HttpRequest,
    session: Session,
    query: web::Query<EventsQuery>,
    store: web::Data<ReportStore>,
    registry: web::Data<UiRegistry>,
) -> impl Responder {
    let type_filter = query
        .event_type
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let limit = query.limit.unwrap_or(200).clamp(1, MAX_EVENTS);
    let filter = EventFilter {
        event_type: type_filter.clone(),
        ..EventFilter::default()
    };
    let (rows, counts) = match read_report(store, move |store| {
        Ok((store.events(&filter, limit)?, store.event_counts()?))
    })
    .await
    {
        Ok(report) => report,
        Err(error) => return unavailable(error),
    };
    let event_types: BTreeSet<String> = counts.keys().cloned().collect();
    let total: usize = match &type_filter {
        Some(wanted) => counts.get(wanted).copied().unwrap_or(0),
        None => counts.values().sum(),
    };
    let shown: Vec<Value> = rows.iter().map(event_row).collect();
    let mut context = Context::new();
    context.insert("total", &total);
    context.insert("shown", &shown.len());
    context.insert("events", &shown);
    context.insert("event_types", &event_types);
    context.insert("type_filter", &type_filter);
    render(
        &registry,
        &request,
        &session,
        "audit/events.html",
        "Audit events",
        context,
        vec![
            Breadcrumb::link("Workbench", "/"),
            Breadcrumb::current("Events"),
        ],
    )
    .await
}

#[derive(Default, Deserialize, Serialize, Clone)]
struct WorkflowQuery {
    session_id: Option<String>,
    task_id: Option<String>,
    todo_id: Option<String>,
    return_to: Option<String>,
    q: Option<String>,
    agent: Option<String>,
    model: Option<String>,
    status: Option<String>,
    path: Option<String>,
    phase: Option<String>,
    prompts: Option<String>,
    since: Option<String>,
    until: Option<String>,
    sort: Option<String>,
    page: Option<usize>,
    per_page: Option<usize>,
    show_prompts: Option<usize>,
    show_tasks: Option<usize>,
    show_events: Option<usize>,
    detail_offset: Option<usize>,
    todos_offset: Option<usize>,
    event_q: Option<String>,
    event_category: Option<String>,
    event_status: Option<String>,
    /// `all` shows every event with its evidence, `flow` draws the signal as a
    /// diagram; otherwise the signal list.
    view: Option<String>,
    /// `oldest` lists the timeline in source order; otherwise newest first.
    order: Option<String>,
    /// Directory quick filters: `needs`, `unfinished` or `verified`.
    attention: Option<String>,
    /// `show` lists sessions with no prompt, task, plan, check or decision.
    empty: Option<String>,
    /// `/workflow/items` only: which list to page and the slice to return.
    list: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
    #[serde(skip)]
    timezone: Option<String>,
}

fn url_component(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn directory_url(query: &WorkflowQuery, page: usize) -> String {
    let mut fields = Vec::new();
    for key in [
        "q",
        "agent",
        "model",
        "status",
        "path",
        "phase",
        "prompts",
        "since",
        "until",
        "sort",
        "attention",
        "empty",
    ] {
        if let Some(value) = serde_json::to_value(query).unwrap()[key]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            fields.push(format!("{key}={}", url_component(value)));
        }
    }
    fields.push(format!(
        "per_page={}",
        query.per_page.unwrap_or(25).clamp(1, 100)
    ));
    fields.push(format!("page={page}"));
    format!("/workflow?{}", fields.join("&"))
}

fn valid_date(date: &str) -> bool {
    let bytes = date.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes
            .iter()
            .enumerate()
            .any(|(i, b)| i != 4 && i != 7 && !b.is_ascii_digit())
    {
        return false;
    }
    let year: u32 = date[..4].parse().unwrap();
    let month: u32 = date[5..7].parse().unwrap();
    let day: u32 = date[8..].parse().unwrap();
    let max = match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };
    year > 0 && day > 0 && day <= max
}

/// `Today · Oct 6`, `Yesterday · Oct 5`, or `Sat · Oct 3` for a local `YYYY-MM-DD`.
fn day_heading(day: &str, today: chrono::NaiveDate) -> String {
    let Ok(date) = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
        return "Date unknown".into();
    };
    let prefix = match (today - date).num_days() {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        _ => date.format("%a").to_string(),
    };
    let year = if date.year() == today.year() {
        String::new()
    } else {
        date.format(", %Y").to_string()
    };
    format!("{prefix} · {}{year}", date.format("%b %-d"))
}

/// Share of todos done; sessions without todos rank below every plan.
fn progress_rank(session: &Value) -> (f64, u64) {
    let done = session["verdict"]["todos_done"].as_u64().unwrap_or(0);
    let total = session["verdict"]["todos_total"].as_u64().unwrap_or(0);
    if total == 0 {
        (-1.0, 0)
    } else {
        (done as f64 / total as f64, total)
    }
}

/// Failed checks first, then no checks, then partly and fully passed.
fn checks_rank(session: &Value) -> u8 {
    let checks = &session["verdict"]["checks"];
    let last = |key: &str| checks[key]["last"].as_str().unwrap_or("");
    let results = [last("verify"), last("review")];
    if results.contains(&"failed") {
        0
    } else if results == ["", ""] {
        1
    } else if results == ["passed", "passed"] {
        3
    } else {
        2
    }
}

fn directory_matches(s: &Value, query: &WorkflowQuery) -> bool {
    let clean = |value: &Option<String>| value.as_deref().unwrap_or("").trim().to_owned();
    let terms: Vec<String> = clean(&query.q)
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let path = clean(&query.path).to_lowercase();
    let since = clean(&query.since);
    let until = clean(&query.until);
    let timezone: Tz = query
        .timezone
        .as_deref()
        .and_then(|zone| zone.parse().ok())
        .unwrap_or(chrono_tz::UTC);
    let errors = (!since.is_empty() && !valid_date(&since))
        || (!until.is_empty() && !valid_date(&until))
        || (!since.is_empty() && !until.is_empty() && since > until);

    if errors {
        return false;
    }
    if [
        (&query.agent, "agent"),
        (&query.model, "model"),
        (&query.status, "status"),
    ]
    .iter()
    .any(|(wanted, key)| {
        !clean(wanted).is_empty() && s[*key].as_str().unwrap_or("") != clean(wanted)
    }) {
        return false;
    }
    if !s["cwd"]
        .as_str()
        .unwrap_or("")
        .to_lowercase()
        .contains(&path)
    {
        return false;
    }
    if !clean(&query.phase).is_empty()
        && !s["phases"].as_array().is_some_and(|phases| {
            phases
                .iter()
                .any(|phase| phase.as_str() == Some(clean(&query.phase).as_str()))
        })
        && !s["tasks"].as_object().is_some_and(|tasks| {
            tasks
                .values()
                .any(|t| t["phase"].as_str().unwrap_or("") == clean(&query.phase))
        })
    {
        return false;
    }
    let verdict = &s["verdict"];
    match clean(&query.attention).as_str() {
        "needs" if verdict["attention"].as_array().is_none_or(Vec::is_empty) => return false,
        "unfinished" if verdict["unfinished"] != true => return false,
        "verified" if verdict["verified"] != true => return false,
        _ => {}
    }
    let prompt_count = s["prompt_count"]
        .as_u64()
        .map(|n| n as usize)
        .unwrap_or_else(|| s["prompts"].as_array().map_or(0, Vec::len));
    if (clean(&query.prompts) == "recorded" && prompt_count == 0)
        || (clean(&query.prompts) == "none" && prompt_count > 0)
    {
        return false;
    }
    let date = local_activity_date(s["last_at"].as_str().unwrap_or(""), timezone);
    if (!since.is_empty() && date.as_str() < since.as_str())
        || (!until.is_empty() && date.as_str() > until.as_str())
    {
        return false;
    }
    let mut words = Vec::new();
    for key in [
        "label",
        "session_name",
        "herdr_tab",
        "agent",
        "model",
        "cwd",
        "status",
        "session_id",
        "initial_goal",
    ] {
        if let Some(text) = s[key].as_str() {
            words.push(text);
        }
    }
    for task in s["tasks"]
        .as_object()
        .into_iter()
        .flat_map(|tasks| tasks.values())
    {
        for key in [
            "name",
            "description",
            "outcome",
            "status",
            "phase",
            "task_id",
        ] {
            if let Some(text) = task[key].as_str() {
                words.push(text);
            }
        }
    }
    for prompt in s["prompts"].as_array().into_iter().flatten() {
        if let Some(text) = prompt["text"].as_str() {
            words.push(text);
        }
    }
    for event in s["events"].as_array().into_iter().flatten() {
        for key in ["name", "description", "outcome", "selected", "tool_name"] {
            if let Some(text) = event["payload"][key].as_str() {
                words.push(text);
            }
        }
        for option in event["payload"]["options"].as_array().into_iter().flatten() {
            if let Some(text) = option.as_str() {
                words.push(text);
            }
        }
    }
    let searchable = s["search_text"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| words.join(" ").to_lowercase());
    terms.iter().all(|term| searchable.contains(term))
}

fn session_directory(sessions: &[Value], query: &WorkflowQuery) -> Value {
    let clean = |value: &Option<String>| value.as_deref().unwrap_or("").trim().to_owned();
    let since = clean(&query.since);
    let until = clean(&query.until);
    let timezone: Tz = query
        .timezone
        .as_deref()
        .and_then(|zone| zone.parse().ok())
        .unwrap_or(chrono_tz::UTC);
    let today = Utc::now().with_timezone(&timezone).date_naive();
    let mut errors = Vec::new();
    if (!since.is_empty() && !valid_date(&since)) || (!until.is_empty() && !valid_date(&until)) {
        errors.push("Use valid YYYY-MM-DD dates for the activity range.");
    }
    if !since.is_empty() && !until.is_empty() && since > until {
        errors.push("Activity from must be on or before activity through.");
    }
    let mut facets = serde_json::Map::new();
    for key in ["agent", "model", "status"] {
        let values: BTreeSet<&str> = sessions.iter().filter_map(|s| s[key].as_str()).collect();
        facets.insert(key.into(), json!(values));
    }
    let phases: BTreeSet<&str> = sessions
        .iter()
        .flat_map(|s| s["tasks"].as_object().into_iter().flat_map(|t| t.values()))
        .filter_map(|t| t["phase"].as_str().filter(|s| !s.is_empty()))
        .chain(
            sessions
                .iter()
                .flat_map(|s| s["phases"].as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                .filter(|phase| !phase.is_empty()),
        )
        .collect();
    facets.insert("phase".into(), json!(phases));
    let mut matching: Vec<Value> = sessions
        .iter()
        .filter(|s| directory_matches(s, query))
        .cloned()
        .collect();
    // Sessions with nothing to review stay out of the list unless asked for.
    let show_empty = clean(&query.empty) == "show";
    let hidden_empty = if show_empty {
        0
    } else {
        let before = matching.len();
        matching.retain(|s| s["empty"] != true);
        before - matching.len()
    };
    for s in &mut matching {
        if s["task_count"].is_null() {
            let tasks = s["tasks"].as_object().cloned().unwrap_or_default();
            s["task_count"] = json!(tasks.len());
            s["completed_tasks"] = json!(tasks
                .values()
                .filter(|t| t["status"] == "completed")
                .count());
            s["prompt_count"] = json!(s["prompts"].as_array().map_or(0, Vec::len));
            let description = s["events"]
                .as_array()
                .into_iter()
                .flatten()
                .find_map(|e| {
                    if e["payload"]["name"]
                        .as_str()
                        .is_some_and(|n| n != "Session work")
                    {
                        e["payload"]["description"].as_str()
                    } else {
                        None
                    }
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| s["initial_goal"].as_str().unwrap_or(""));
            let preview: String = description.chars().take(180).collect();
            s["preview"] = json!(if description.chars().count() > 180 {
                format!("{preview}…")
            } else {
                preview
            });
        }
        for key in ["first_at", "last_at"] {
            let value = s[key].as_str().unwrap_or("");
            s[format!("{key}_display")] = json!(value.get(..19).unwrap_or(value).replace('T', " "));
        }
        // One square per todo, capped so a long plan still fits the row.
        let (done, total) = (
            s["verdict"]["todos_done"].as_u64().unwrap_or(0),
            s["verdict"]["todos_total"].as_u64().unwrap_or(0),
        );
        let squares = total.min(8);
        let filled = (done * squares).checked_div(total).unwrap_or(0);
        s["todo_squares"] = json!((0..squares).map(|i| i < filled).collect::<Vec<_>>());
        s["local_day"] = json!(local_activity_date(
            s["last_at"].as_str().unwrap_or(""),
            timezone
        ));
    }
    let sort = clean(&query.sort);
    // Column sorts take a `_desc` suffix for the reverse order; `latest` is `oldest` reversed.
    let (key, descending) = match sort.as_str() {
        "" | "latest" => ("oldest", true),
        other => other
            .strip_suffix("_desc")
            .map_or((other, false), |key| (key, true)),
    };
    matching.sort_by(|a, b| {
        let comparison = match key {
            "oldest" => a["last_at"].as_str().cmp(&b["last_at"].as_str()),
            "name" => a["label"]
                .as_str()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&b["label"].as_str().unwrap_or("").to_lowercase()),
            "agent" | "model" | "status" => a[key].as_str().cmp(&b[key].as_str()),
            "path" => a["cwd"].as_str().cmp(&b["cwd"].as_str()),
            "project" => {
                let project = |s: &Value| s["project"].as_str().unwrap_or("").to_lowercase();
                project(a)
                    .cmp(&project(b))
                    .then(a["cwd"].as_str().cmp(&b["cwd"].as_str()))
            }
            "progress" => progress_rank(a)
                .partial_cmp(&progress_rank(b))
                .unwrap_or(std::cmp::Ordering::Equal),
            "checks" => checks_rank(a).cmp(&checks_rank(b)),
            "tasks" => b["task_count"].as_u64().cmp(&a["task_count"].as_u64()),
            "prompts" => b["prompt_count"].as_u64().cmp(&a["prompt_count"].as_u64()),
            _ => b["last_at"].as_str().cmp(&a["last_at"].as_str()),
        };
        let comparison = if descending {
            comparison.reverse()
        } else {
            comparison
        };
        comparison.then(a["session_id"].as_str().cmp(&b["session_id"].as_str()))
    });
    let total = matching.len();
    let per_page = query.per_page.unwrap_or(25).clamp(1, 100);
    let pages = total.div_ceil(per_page).max(1);
    let page = query.page.unwrap_or(1).clamp(1, pages);
    let offset = (page - 1) * per_page;
    let mut rows: Vec<Value> = matching.into_iter().skip(offset).take(per_page).collect();
    // Time-ordered lists read by day; other sorts would scatter the headings.
    if matches!(sort.as_str(), "" | "latest" | "oldest") {
        let mut previous = String::new();
        for row in &mut rows {
            let day = row["local_day"].as_str().unwrap_or("").to_owned();
            if day != previous {
                row["day_heading"] = json!(day_heading(&day, today));
                previous = day;
            }
        }
    }
    let reviewable: Vec<&Value> = sessions.iter().filter(|s| s["empty"] != true).collect();
    let count = |test: &dyn Fn(&Value) -> bool| reviewable.iter().filter(|s| test(s)).count();
    let today_text = today.format("%Y-%m-%d").to_string();
    let pulse = json!({
        "running": count(&|s| s["status"] == "running"),
        "needs": count(&|s| s["verdict"]["attention"].as_array().is_some_and(|a| !a.is_empty())),
        "unfinished": count(&|s| s["verdict"]["unfinished"] == true),
        "verified_today": count(&|s| s["verdict"]["verified"] == true
            && local_activity_date(s["last_at"].as_str().unwrap_or(""), timezone) == today_text),
    });
    let advanced = [
        "agent", "model", "status", "path", "phase", "prompts", "since", "until",
    ]
    .iter()
    .any(|key| {
        !clean(
            &serde_json::to_value(query).unwrap()[*key]
                .as_str()
                .map(str::to_owned),
        )
        .is_empty()
    }) || query.per_page.is_some_and(|n| n != 25);
    let quick = |field: &str, value: &str| {
        let mut next = query.clone();
        next.attention = None;
        next.status = None;
        match field {
            "attention" => next.attention = Some(value.into()),
            "status" => next.status = Some(value.into()),
            _ => {}
        }
        directory_url(&next, 1)
    };
    // Column titles sort on click; a second click on the active column reverses it.
    let columns: Vec<Value> = [
        ("Session", "name", "name_desc", false),
        ("Project", "project", "project_desc", false),
        ("Progress", "progress", "progress_desc", true),
        ("Checks", "checks", "checks_desc", false),
        ("Last active", "oldest", "latest", true),
    ]
    .iter()
    .map(|&(label, ascending, reversed, first_descending)| {
        let current = if sort.is_empty() { "latest" } else { sort.as_str() };
        let active = current == ascending || current == reversed;
        let next = if active {
            if current == ascending { reversed } else { ascending }
        } else if first_descending {
            reversed
        } else {
            ascending
        };
        let mut target = query.clone();
        target.sort = Some(next.into());
        json!({"label": label, "href": directory_url(&target, 1), "active": active,
            "direction": if !active { "" } else if current == reversed { "descending" } else { "ascending" }})
    })
    .collect();
    let mut with_empty = query.clone();
    with_empty.empty = Some("show".into());
    let filters = json!({"q":clean(&query.q),"agent":clean(&query.agent),"model":clean(&query.model),"status":clean(&query.status),"path":clean(&query.path),"phase":clean(&query.phase),"prompts":clean(&query.prompts),"since":since,"until":until,"sort":if sort.is_empty(){"latest"}else{&sort},"per_page":per_page,"attention":clean(&query.attention)});
    let chips = json!([
        {"label": "Needs attention", "count": pulse["needs"], "href": quick("attention", "needs"), "active": clean(&query.attention) == "needs"},
        {"label": "Running", "count": pulse["running"], "href": quick("status", "running"), "active": clean(&query.status) == "running" && clean(&query.attention).is_empty()},
        {"label": "Ended unfinished", "count": pulse["unfinished"], "href": quick("attention", "unfinished"), "active": clean(&query.attention) == "unfinished"},
        {"label": "Verified", "count": Value::Null, "href": quick("attention", "verified"), "active": clean(&query.attention) == "verified"},
    ]);
    json!({"rows":rows,"columns":columns,"total":total,"all_count":sessions.len(),"pulse":pulse,"chips":chips,"advanced":advanced,"hidden_empty":hidden_empty,"show_empty_url":directory_url(&with_empty,1),"show_empty":show_empty,"facets":facets,"filters":filters,"errors":errors,"page":page,"pages":pages,"start":if total==0{0}else{offset+1},"end":(offset+per_page).min(total),"url":directory_url(query,page),"previous":if page>1{directory_url(query,page-1)}else{String::new()},"next":if page<pages{directory_url(query,page+1)}else{String::new()}})
}

/// Query the durable directory in SQLite, returning only the requested page of documents.
fn stored_directory(store: &ReportStore, query: &WorkflowQuery) -> anyhow::Result<Value> {
    use diesel::prelude::*;
    use diesel::sql_types::{BigInt, Text};
    #[derive(QueryableByName)]
    struct Number {
        #[diesel(sql_type = BigInt)]
        value: i64,
    }
    #[derive(QueryableByName)]
    struct Document {
        #[diesel(sql_type = Text)]
        document: String,
    }
    let mut conn = store.connection()?;
    let mut predicate = query.clone();
    predicate.empty = Some("show".into());
    predicate.page = Some(1);
    predicate.per_page = Some(1);
    predicate.q = None;
    // The existing predicate defines the exact Unicode search, dates and all filter semantics.
    // It executes inside SQLite, so only matching page documents cross the database boundary.
    conn.register_sql_function::<Text, BigInt, String, i64, _>(
        "directory_match",
        true,
        move |document| {
            serde_json::from_str::<Value>(&document)
                .ok()
                .map_or(0, |row| i64::from(directory_matches(&row, &predicate)))
        },
    )?;
    conn.register_sql_function::<Text, Text, String, String, _>(
        "directory_search",
        true,
        |document| {
            let row = serde_json::from_str::<Value>(&document).unwrap_or(Value::Null);
            let p = &row["payload"];
            let mut words = ["name", "description", "outcome", "selected", "tool_name"]
                .iter()
                .filter_map(|k| p[k].as_str())
                .collect::<Vec<_>>();
            words.extend(
                p["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str),
            );
            words.join(" ").to_lowercase()
        },
    )?;
    conn.register_sql_function::<Text, Text, String, String, _>("directory_lower", true, |s| {
        s.to_lowercase()
    })?;
    let timezone: Tz = query
        .timezone
        .as_deref()
        .and_then(|s| s.parse().ok())
        .unwrap_or(chrono_tz::UTC);
    conn.register_sql_function::<Text, Text, String, String, _>("directory_day", true, move |s| {
        local_activity_date(&s, timezone)
    })?;
    conn.transaction::<_, anyhow::Error, _>(|conn| {
        let base = "dashboard_reports.key >= 'directory:' AND dashboard_reports.key < 'directory;'";
        let has_filters = [&query.q, &query.agent, &query.model, &query.status, &query.path,
            &query.phase, &query.prompts, &query.since, &query.until, &query.attention]
            .iter().any(|value| value.as_deref().is_some_and(|s| !s.trim().is_empty()));
        let filtered = if has_filters { format!("{base} AND directory_match(document)=1") } else { base.to_owned() };
        let mut filtered=filtered;
        for word in query.q.as_deref().unwrap_or("").to_lowercase().split_whitespace() {
            let word=word.replace('\'',"''");
            filtered.push_str(&format!(" AND (instr(COALESCE(json_extract(document,'$.search_text'),''),'{word}')>0 OR EXISTS(SELECT 1 FROM dashboard_events e WHERE e.session_id=substr(dashboard_reports.key,11) AND e.partition='workflow' AND instr(directory_search(e.document),'{word}')>0) OR EXISTS(SELECT 1 FROM dashboard_session_entities e WHERE e.session=substr(dashboard_reports.key,11) AND e.category='prompt' AND json_extract(e.document,'$.complete')=1 AND instr(directory_lower(json_extract(e.document,'$.text')),'{word}')>0))"));
        }
        let visible = if query.empty.as_deref().unwrap_or("").trim() == "show" { filtered.clone() } else { format!("{filtered} AND COALESCE(json_extract(document,'$.empty'),0) != 1") };
        let count = |conn: &mut SqliteConnection, condition: &str| -> anyhow::Result<usize> {
            Ok(diesel::sql_query(format!("SELECT COUNT(*) AS value FROM dashboard_reports WHERE {condition}")).get_result::<Number>(conn)?.value as usize)
        };
        let all = count(conn, base)?;
        let total = count(conn, &visible)?;
        let hidden = if query.empty.as_deref().unwrap_or("").trim() == "show" { 0 } else { count(conn, &filtered)? - total };
        let per_page = query.per_page.unwrap_or(25).clamp(1,100);
        let pages = total.div_ceil(per_page).max(1);
        let page = query.page.unwrap_or(1).clamp(1,pages);
        let sort = query.sort.as_deref().unwrap_or("").trim();
        let (key, desc) = match sort { "" | "latest" => ("oldest", true), x => x.strip_suffix("_desc").map_or((x,false), |x| (x,true)) };
        let expression = match key {
            "oldest" => "json_extract(document,'$.last_at')",
            "name" => "directory_lower(COALESCE(json_extract(document,'$.label'),''))",
            "agent" => "json_extract(document,'$.agent')",
            "model" => "json_extract(document,'$.model')",
            "status" => "json_extract(document,'$.status')",
            "path" => "json_extract(document,'$.cwd')",
            "project" => "directory_lower(COALESCE(json_extract(document,'$.project'),'')), json_extract(document,'$.cwd')",
            "progress" => "CASE WHEN COALESCE(json_extract(document,'$.verdict.todos_total'),0)=0 THEN -1.0 ELSE 1.0*COALESCE(json_extract(document,'$.verdict.todos_done'),0)/json_extract(document,'$.verdict.todos_total') END, COALESCE(json_extract(document,'$.verdict.todos_total'),0)",
            "checks" => "CASE WHEN json_extract(document,'$.verdict.checks.verify.last')='failed' OR json_extract(document,'$.verdict.checks.review.last')='failed' THEN 0 WHEN COALESCE(json_extract(document,'$.verdict.checks.verify.last'),'')='' AND COALESCE(json_extract(document,'$.verdict.checks.review.last'),'')='' THEN 1 WHEN json_extract(document,'$.verdict.checks.verify.last')='passed' AND json_extract(document,'$.verdict.checks.review.last')='passed' THEN 3 ELSE 2 END",
            "tasks" => "-json_extract(document,'$.task_count')",
            "prompts" => "-json_extract(document,'$.prompt_count')",
            _ => "json_extract(document,'$.last_at') DESC",
        };
        // Multi-key sorts reverse every key, with session ID always ascending as the tie-break.
        let direction = if desc { "DESC" } else { "ASC" };
        let order = match key {
            "project" => format!("directory_lower(COALESCE(json_extract(document,'$.project'),'')) {direction}, json_extract(document,'$.cwd') {direction}"),
            "progress" => format!("CASE WHEN COALESCE(json_extract(document,'$.verdict.todos_total'),0)=0 THEN -1.0 ELSE 1.0*COALESCE(json_extract(document,'$.verdict.todos_done'),0)/json_extract(document,'$.verdict.todos_total') END {direction}, COALESCE(json_extract(document,'$.verdict.todos_total'),0) {direction}"),
            _ if !matches!(key, "oldest"|"name"|"agent"|"model"|"status"|"path"|"checks"|"tasks"|"prompts") => format!("json_extract(document,'$.last_at') {}", if desc {"ASC"} else {"DESC"}),
            _ => format!("{expression} {direction}"),
        };
        let sql = format!("SELECT document FROM dashboard_reports WHERE {visible} ORDER BY {order}, json_extract(document,'$.session_id') ASC LIMIT {per_page} OFFSET {}", (page-1)*per_page);
        let rows: Vec<Value> = diesel::sql_query(sql).load::<Document>(conn)?.into_iter().map(|r| serde_json::from_str(&r.document)).collect::<Result<_,_>>()?;
        let mut page_query = WorkflowQuery { sort: query.sort.clone(), timezone: query.timezone.clone(), per_page: Some(100), empty: Some("show".into()), ..Default::default() };
        page_query.page = Some(1);
        let rendered = session_directory(&rows, &page_query);
        let mut result = session_directory(&[], query);
        result["rows"] = rendered["rows"].clone();
        for (key, value) in [("total",total),("all_count",all),("hidden_empty",hidden),("page",page),("pages",pages),("start",if total==0 {0} else {(page-1)*per_page+1}),("end",(page*per_page).min(total))] { result[key]=json!(value); }
        result["url"] = json!(directory_url(query,page));
        result["previous"] = json!(if page>1 { directory_url(query,page-1) } else { String::new() });
        result["next"] = json!(if page<pages { directory_url(query,page+1) } else { String::new() });
        for key in ["agent","model","status"] {
            let sql = format!("SELECT DISTINCT json_extract(document,'$.{key}') AS document FROM dashboard_reports WHERE {base} AND json_type(document,'$.{key}')='text' ORDER BY document");
            let values = diesel::sql_query(sql).load::<Document>(conn)?.into_iter().map(|r| r.document).collect::<Vec<_>>();
            result["facets"][key] = json!(values);
        }
        let phases = diesel::sql_query(format!("SELECT DISTINCT value AS document FROM dashboard_reports, json_each(dashboard_reports.document,'$.phases') WHERE {base} AND value != '' UNION SELECT DISTINCT json_extract(value,'$.phase') AS document FROM dashboard_reports, json_each(dashboard_reports.document,'$.tasks') WHERE {base} AND json_type(value,'$.phase')='text' AND json_extract(value,'$.phase') != '' ORDER BY document")).load::<Document>(conn)?.into_iter().map(|r|r.document).collect::<Vec<_>>();
        result["facets"]["phase"] = json!(phases);
        let reviewable = format!("{base} AND COALESCE(json_extract(document,'$.empty'),0) != 1");
        for (name, condition) in [("running", "json_extract(document,'$.status')='running'".to_owned()),("needs", "COALESCE(json_array_length(document,'$.verdict.attention'),0)>0".to_owned()),("unfinished", "json_extract(document,'$.verdict.unfinished')=1".to_owned()),("verified_today", format!("json_extract(document,'$.verdict.verified')=1 AND directory_day(COALESCE(json_extract(document,'$.last_at'),''))='{}'", Utc::now().with_timezone(&timezone).format("%Y-%m-%d")))] {
            result["pulse"][name] = json!(count(conn,&format!("{reviewable} AND {condition}"))?);
        }
        result["chips"][0]["count"] = result["pulse"]["needs"].clone();
        result["chips"][1]["count"] = result["pulse"]["running"].clone();
        result["chips"][2]["count"] = result["pulse"]["unfinished"].clone();
        Ok(result)
    })
}

#[get("/workflow")]
async fn workflow_page(
    request: HttpRequest,
    session: Session,
    query: web::Query<WorkflowQuery>,
    store: web::Data<ReportStore>,
    registry: web::Data<UiRegistry>,
) -> impl Responder {
    let mut query = query.into_inner();
    query.timezone = Some(client_timezone(&request).name().to_owned());
    let selected_id = query.session_id.clone();
    let directory_query = query.clone();
    let indexed_query = query.clone();
    let (directory, selected, has_sessions) =
        match read_report(store, move |store| match selected_id {
            Some(id) => {
                let mut selected = store.workflow_page(
                    &id,
                    indexed_query.show_prompts.unwrap_or(FIRST_ROWS),
                    indexed_query.show_tasks.unwrap_or(FIRST_ROWS),
                    indexed_query.task_id.as_deref(),
                    indexed_query.detail_offset.unwrap_or(0),
                )?;
                let first = if signal_view(&indexed_query) {
                    FIRST_SIGNAL
                } else {
                    FIRST_EVENTS
                };
                let limit = indexed_query
                    .show_events
                    .unwrap_or(first)
                    .clamp(1, MAX_PAGE);
                if let Some(session) = &mut selected {
                    if indexed_query.list.as_deref() == Some("prompts") {
                        session["prompts"] = json!(
                            store
                                .session_prompts(
                                    &id,
                                    indexed_query.offset.unwrap_or(0),
                                    indexed_query.limit.unwrap_or(MORE_ROWS).min(MAX_PAGE)
                                )?
                                .unwrap()
                                .0
                        );
                    }
                    if indexed_query.list.as_deref() == Some("tasks") {
                        session["task_list"] = json!(
                            store
                                .session_tasks(
                                    &id,
                                    indexed_query.offset.unwrap_or(0),
                                    indexed_query.limit.unwrap_or(MORE_ROWS).min(MAX_PAGE)
                                )?
                                .unwrap()
                                .0
                        );
                    }
                    if indexed_query.list.is_none() {
                        let mut orphans = store.session_orphan_context(&id)?;
                        orphans
                            .iter_mut()
                            .for_each(crate::workflow::context_display);
                        session["orphan_context"] = json!(orphans);
                    }
                    session["todo_rows"] = json!(store.session_todos(
                        &id,
                        indexed_query.todos_offset.unwrap_or(0),
                        50
                    )?);
                    let (rows, total) = stored_timeline(
                        store,
                        &id,
                        &indexed_query,
                        if indexed_query.list.as_deref() == Some("timeline") {
                            indexed_query.offset.unwrap_or(0)
                        } else {
                            0
                        },
                        limit,
                    )?
                    .unwrap();
                    session["indexed_rows"] = json!(rows);
                    session["indexed_total"] = json!(total);
                    if flow_view(&indexed_query) {
                        let (_, total) =
                            stored_timeline(store, &id, &indexed_query, 0, 1)?.unwrap();
                        let mut flow_query = indexed_query.clone();
                        flow_query.order = Some("oldest".into());
                        session["flow_rows"] = json!(
                            stored_timeline(
                                store,
                                &id,
                                &flow_query,
                                total.saturating_sub(FLOW_MAX),
                                FLOW_MAX
                            )?
                            .unwrap()
                            .0
                        );
                        session["flow_total"] = json!(total);
                    }
                }
                Ok((Value::Null, selected, store.session_count()? > 0))
            }
            None => {
                let directory = stored_directory(store, &directory_query)?;
                let has_sessions = directory["all_count"].as_u64().unwrap_or(0) > 0;
                Ok((directory, None, has_sessions))
            }
        })
        .await
        {
            Ok(report) => report,
            Err(error) => return unavailable(error),
        };
    if query.session_id.is_none() {
        let mut context = Context::new();
        context.insert("directory", &directory);
        return render(
            &registry,
            &request,
            &session,
            "audit/sessions.html",
            "Workflow sessions",
            context,
            vec![
                Breadcrumb::link("Workbench", "/"),
                Breadcrumb::current("Workflow"),
            ],
        )
        .await;
    }
    let mut context = Context::new();
    context.insert("sessions", &has_sessions);
    context.insert("selected", &selected);
    if let Some(session) = &selected {
        session_view(session, &query, &mut context);
    }
    render(
        &registry,
        &request,
        &session,
        "audit/workflow.html",
        "Workflow session",
        context,
        vec![
            Breadcrumb::link("Workbench", "/"),
            Breadcrumb::link("Workflow sessions", "/workflow"),
            Breadcrumb::current("Session details"),
        ],
    )
    .await
}

fn trimmed(value: &Option<String>) -> String {
    value.as_deref().unwrap_or("").trim().to_owned()
}

fn return_to(query: &WorkflowQuery) -> &str {
    query
        .return_to
        .as_deref()
        .filter(|s| *s == "/workflow" || s.starts_with("/workflow?"))
        .unwrap_or("/workflow")
}

/// A session-page URL that keeps the selected session, task scope and timeline
/// filters, plus `extra` fields such as list sizes or a fragment slice.
fn session_url(query: &WorkflowQuery, base: &str, extra: &[(&str, String)]) -> String {
    let scope = [
        ("session_id", &query.session_id),
        ("task_id", &query.task_id),
        ("todo_id", &query.todo_id),
        ("event_q", &query.event_q),
        ("event_category", &query.event_category),
        ("event_status", &query.event_status),
        ("view", &query.view),
        ("order", &query.order),
    ];
    let fields: Vec<String> = scope
        .iter()
        .map(|(key, value)| (*key, trimmed(value)))
        .chain(extra.iter().cloned())
        .chain([("return_to", return_to(query).to_owned())])
        .filter(|(_, value)| !value.is_empty())
        .map(|(key, value)| format!("{key}={}", url_component(&value)))
        .collect();
    format!("{base}?{}", fields.join("&"))
}

/// Timeline events for the selected task or todo that match the search words,
/// category and result. Filtering here keeps counts and paging true for the
/// whole session rather than only the rows already on the page.
fn timeline<'a>(session: &'a Value, query: &WorkflowQuery) -> Vec<&'a Value> {
    let words: Vec<String> = trimmed(&query.event_q)
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let category = trimmed(&query.event_category);
    let status = trimmed(&query.event_status);
    session["events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| {
            let p = &e["payload"];
            // A long prompt arrives in parts; the timeline shows it once.
            (e["event_type"] != "workflow.prompt_recorded"
                || p["part_index"].as_u64().unwrap_or(0) == 0)
                && e["event_type"] != "workflow.context_recorded"
                && query.task_id.as_deref().is_none_or(|id| p["task_id"] == id)
                && query.todo_id.as_deref().is_none_or(|id| p["todo_id"] == id)
                && (category.is_empty() || e["category"] == category.as_str())
                && (status.is_empty() || e["result_status"] == status.as_str())
        })
        .filter(|e| {
            if words.is_empty() {
                return true;
            }
            let mut text = String::new();
            for key in [
                "title",
                "task_name",
                "explanation",
                "result_status",
                "event_type",
            ] {
                text.push_str(e[key].as_str().unwrap_or(""));
                text.push(' ');
            }
            for (key, value) in e["payload"].as_object().into_iter().flatten() {
                match value {
                    Value::String(s) if key != "text" => text.push_str(s),
                    Value::Number(n) => text.push_str(&n.to_string()),
                    Value::Array(items) => items
                        .iter()
                        .filter_map(Value::as_str)
                        .for_each(|s| text.push_str(s)),
                    _ => {}
                }
                text.push(' ');
            }
            let text = text.to_lowercase();
            words.iter().all(|word| text.contains(word))
        })
        .collect()
}

fn stored_timeline(
    store: &ReportStore,
    id: &str,
    query: &WorkflowQuery,
    offset: usize,
    limit: usize,
) -> anyhow::Result<Option<(Vec<Value>, usize)>> {
    let Some((mut rows, total)) = stored_timeline_rows(store, id, query, offset, limit)? else {
        return Ok(None);
    };
    attach_turn_context(store, id, &mut rows)?;
    Ok(Some((rows, total)))
}

/// Give each prompt row on this page its stored turn context, read by prompt ID.
fn attach_turn_context(store: &ReportStore, id: &str, rows: &mut [Value]) -> anyhow::Result<()> {
    let is_prompt =
        |row: &Value| row["category"] == "prompt" && row["payload"]["prompt_id"].as_str().is_some();
    let mut ids: Vec<String> = rows
        .iter()
        .filter(|row| is_prompt(row))
        .filter_map(|row| row["payload"]["prompt_id"].as_str().map(str::to_owned))
        .collect();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Ok(());
    }
    let turns = store.session_context(id, &ids)?;
    for row in rows.iter_mut().filter(|row| is_prompt(row)) {
        if let Some(turn) = row["payload"]["prompt_id"]
            .as_str()
            .and_then(|prompt| turns.get(prompt))
        {
            row["turn_context"] = turn.clone();
            crate::workflow::context_display(&mut row["turn_context"]);
        }
    }
    Ok(())
}

fn stored_timeline_rows(
    store: &ReportStore,
    id: &str,
    query: &WorkflowQuery,
    offset: usize,
    limit: usize,
) -> anyhow::Result<Option<(Vec<Value>, usize)>> {
    if indexed_timeline(query) {
        let (view, order) = timeline_index_keys(query);
        return store.session_timeline(id, view, order, offset, limit);
    }
    let filter = query.clone();
    store.filtered_timeline(
        id,
        signal_view(query),
        newest_first(query),
        offset,
        limit,
        move |row| !timeline(&json!({"events":[row]}), &filter).is_empty(),
    )
}

/// The list-size field that keeps a list's length across a full page load.
fn show_key(list: &str) -> (&'static str, &'static str, usize) {
    match list {
        "prompts" => ("show_prompts", "prompts", MORE_ROWS),
        "tasks" => ("show_tasks", "tasks", MORE_ROWS),
        _ => ("show_events", "events", MORE_EVENTS),
    }
}

/// The "Showing n of m · Show more" control under a list. `url` reloads the page
/// with a longer list when scripts are off; `src` returns just the next rows.
fn more(query: &WorkflowQuery, list: &str, shown: usize, total: usize) -> Value {
    let (key, noun, step) = show_key(list);
    let shown = shown.min(total);
    let next = (shown + step).min(total);
    let mut sizes: Vec<(&str, String)> = [
        ("show_prompts", query.show_prompts),
        ("show_tasks", query.show_tasks),
        ("show_events", query.show_events),
    ]
    .into_iter()
    .filter(|(field, _)| *field != key)
    .filter_map(|(field, size)| size.map(|size| (field, size.to_string())))
    .collect();
    sizes.push((key, next.min(MAX_PAGE).to_string()));
    if next > MAX_PAGE || query.list.as_deref() == Some(list) {
        sizes.push(("list", list.to_owned()));
        sizes.push(("offset", shown.to_string()));
        sizes.push(("limit", step.to_string()));
    }
    let slice = [
        ("list", list.to_owned()),
        ("offset", shown.to_string()),
        ("limit", step.to_string()),
    ];
    json!({
        "list": list, "noun": noun, "shown": shown, "total": total, "step": next - shown,
        "url": format!("{}#{list}", session_url(query, "/workflow", &sizes)),
        "src": session_url(query, "/workflow/items", &slice),
    })
}

/// The signal view folds tool calls and drops bookkeeping; `view=all` keeps every event.
fn signal_view(query: &WorkflowQuery) -> bool {
    trimmed(&query.view) != "all"
}

/// Timeline rows for the current view, after the task, todo and search filters.
fn timeline_rows(session: &Value, query: &WorkflowQuery) -> Vec<Value> {
    let events: Vec<Value> = timeline(session, query).into_iter().cloned().collect();
    let rows = if signal_view(query) {
        crate::workflow::signal_items(&events)
    } else {
        events
    };
    match (newest_first(query), signal_view(query)) {
        (false, _) => rows,
        (true, true) => crate::workflow::newest_first(rows),
        (true, false) => rows.into_iter().rev().collect(),
    }
}

/// `view=flow` draws the signal timeline as a diagram of blocks per prompt.
fn flow_view(query: &WorkflowQuery) -> bool {
    trimmed(&query.view) == "flow"
}

/// The icon and kind label that tell a flow block's event type at a glance.
fn flow_icon(item: &Value) -> (&'static str, &'static str) {
    let kind = item["event_type"]
        .as_str()
        .unwrap_or("")
        .trim_start_matches("workflow.");
    match (
        item["category"].as_str().unwrap_or(""),
        item["tone"].as_str(),
    ) {
        ("burst", _) => ("tools", "Tool calls"),
        ("prompt", _) => ("prompt", "Prompt"),
        ("tool", _) => ("tool-fail", "Tool failure"),
        ("check", Some("ok")) => ("check-ok", "Check"),
        ("check", Some("fail")) => ("check-fail", "Check"),
        ("check", _) => ("check", "Check"),
        ("decision", _) => ("decision", "Decision"),
        ("todo", _) => ("todo", "Todo"),
        ("plan", _) => ("plan", "Plan"),
        ("phase", _) => ("phase", "Phase"),
        ("task", _) if kind == "task_completed" => ("task-done", "Task"),
        ("task", _) if kind == "task_blocked" => ("task-blocked", "Task"),
        ("task", _) => ("task", "Task"),
        ("session", _) => ("session", "Session"),
        _ => ("event", "Event"),
    }
}

/// MCP tools read as `mcp__server__tool`; the diagram shows the tool part.
fn short_tool(name: &str) -> &str {
    match name.strip_prefix("mcp__") {
        Some(rest) => rest.rsplit("__").next().unwrap_or(rest),
        None => name,
    }
}

/// A flow block's recorded fields for the inspector, without identifiers every
/// event of the session shares and without empty values.
fn flow_fields(payload: &Value) -> Vec<Value> {
    payload
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| !matches!(key.as_str(), "session_id" | "schema_version"))
        .filter_map(|(key, value)| {
            let text = match value {
                Value::Null | Value::Object(_) => return None,
                Value::String(text) if text.trim().is_empty() => return None,
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            Some(json!({"key": key.replace('_', " "), "value": text}))
        })
        .collect()
}

/// The signal timeline as a diagram: one lane per prompt, its blocks in the
/// order they happened. Newest first puts the latest lane on top; blocks inside
/// a lane always read left to right. Events before the first prompt form a
/// lane without a prompt.
fn flow_lanes(session: &Value, query: &WorkflowQuery) -> Value {
    let events: Vec<Value> = timeline(session, query).into_iter().cloned().collect();
    let mut items = session["flow_rows"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| crate::workflow::signal_items(&events));
    let total = session["flow_total"]
        .as_u64()
        .map_or(items.len(), |n| n as usize);
    let hidden = total.saturating_sub(FLOW_MAX);
    let remove = items.len().saturating_sub(FLOW_MAX);
    items.drain(..remove);
    let mut lanes: Vec<Value> = Vec::new();
    for (index, mut item) in items.into_iter().enumerate() {
        let (icon, kind) = flow_icon(&item);
        item["flow_id"] = json!(format!("flow-{index}"));
        item["icon"] = json!(icon);
        item["kind"] = json!(kind);
        item["fields"] = json!(flow_fields(&item["payload"]));
        for list in ["tools", "call_list"] {
            let key = if list == "tools" { "name" } else { "tool" };
            for entry in item[list].as_array_mut().into_iter().flatten() {
                let short = short_tool(entry[key].as_str().unwrap_or("")).to_owned();
                entry["short"] = json!(short);
            }
        }
        if item["category"] == "prompt" || lanes.is_empty() {
            lanes.push(json!({"prompt": Value::Null, "blocks": []}));
        }
        let lane = lanes.last_mut().unwrap();
        if item["category"] == "prompt" {
            lane["prompt"] = item.clone();
        }
        lane["blocks"].as_array_mut().unwrap().push(item);
    }
    if newest_first(query) {
        lanes.reverse();
    }
    json!({"lanes": lanes, "total": total, "hidden": hidden})
}

/// The latest events lead unless `order=oldest` asks for source order.
fn newest_first(query: &WorkflowQuery) -> bool {
    trimmed(&query.order) != "oldest"
}

/// The link that flips the timeline order, keeping the view and filters.
fn order_toggle(query: &WorkflowQuery) -> Value {
    let next = WorkflowQuery {
        order: newest_first(query).then(|| "oldest".to_owned()),
        show_events: None,
        ..query.clone()
    };
    json!({
        "label": if newest_first(query) { "Oldest first" } else { "Newest first" },
        "current": if newest_first(query) { "newest first" } else { "oldest first" },
        "href": format!("{}#timeline", session_url(&next, "/workflow", &[])),
    })
}

fn timeline_more(query: &WorkflowQuery, shown: usize, total: usize) -> Value {
    let mut more = more(query, "timeline", shown, total);
    if signal_view(query) {
        more["noun"] = json!("entries");
    }
    more
}

fn indexed_timeline(query: &WorkflowQuery) -> bool {
    !flow_view(query)
        && query.task_id.is_none()
        && query.todo_id.is_none()
        && trimmed(&query.event_q).is_empty()
        && trimmed(&query.event_category).is_empty()
        && trimmed(&query.event_status).is_empty()
}
fn timeline_index_keys(query: &WorkflowQuery) -> (&'static str, &'static str) {
    (
        if signal_view(query) { "signal" } else { "all" },
        if newest_first(query) {
            "newest"
        } else {
            "oldest"
        },
    )
}

/// Quick timeline views: the curated signal, every raw event, and one-click
/// filters for failures, decisions and checks.
fn timeline_chips(session: &Value, query: &WorkflowQuery) -> Value {
    let category = trimmed(&query.event_category);
    let status = trimmed(&query.event_status);
    let unfiltered = category.is_empty() && status.is_empty() && trimmed(&query.event_q).is_empty();
    let verdict = &session["verdict"];
    let checks: u64 = verdict["checks"]
        .as_object()
        .into_iter()
        .flat_map(|c| c.values())
        .filter_map(|c| c["total"].as_u64())
        .sum();
    let failures = session["analysis"]["failed"].as_u64().unwrap_or(0)
        + session["analysis"]["check_failures"].as_u64().unwrap_or(0);
    // Failure, decision and check filters keep the view they were chosen from.
    let current = match trimmed(&query.view).as_str() {
        "all" => Some("all"),
        "flow" => Some("flow"),
        _ => None,
    };
    let link = |view: Option<&str>, category: Option<&str>, status: Option<&str>| {
        let next = WorkflowQuery {
            view: view.map(Into::into),
            event_category: category.map(Into::into),
            event_status: status.map(Into::into),
            event_q: None,
            show_events: None,
            ..query.clone()
        };
        format!("{}#timeline", session_url(&next, "/workflow", &[]))
    };
    json!([
        {"label": "Signal", "href": link(None, None, None), "active": signal_view(query) && !flow_view(query) && unfiltered, "count": Value::Null},
        {"label": "Flow", "href": link(Some("flow"), None, None), "active": flow_view(query) && unfiltered, "count": Value::Null},
        {"label": "Raw events", "href": link(Some("all"), None, None), "active": !signal_view(query) && unfiltered, "count": session["event_count"].as_u64().unwrap_or_else(|| session["events"].as_array().map_or(0, |events| events.len() as u64))},
        {"label": "Failures", "href": link(current, None, Some("failed")), "active": status == "failed", "count": failures},
        {"label": "Decisions", "href": link(current, Some("decision"), None), "active": category == "decision", "count": verdict["decisions"]},
        {"label": "Checks", "href": link(current, Some("check"), None), "active": category == "check", "count": checks},
    ])
}

fn page(items: &[Value], offset: usize, limit: usize) -> &[Value] {
    let start = offset.min(items.len());
    &items[start..(start + limit).min(items.len())]
}

fn session_view(session: &Value, query: &WorkflowQuery, context: &mut Context) {
    let size =
        |requested: Option<usize>, first: usize| requested.unwrap_or(first).clamp(1, MAX_PAGE);
    let prompts = session["prompts"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let tasks = session["task_list"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let expanded = session.get("expanded_task").or_else(|| {
        query
            .task_id
            .as_deref()
            .and_then(|id| tasks.iter().find(|t| t["task_id"] == id))
    });
    // A task opened from a link stays visible even when it is past the first rows.
    let task_rows = size(query.show_tasks, FIRST_ROWS)
        .max(expanded.and_then(|t| t["sequence"].as_u64()).unwrap_or(0) as usize);
    let prompt_rows = size(query.show_prompts, FIRST_ROWS);
    let first_events = if signal_view(query) {
        FIRST_SIGNAL
    } else {
        FIRST_EVENTS
    };
    let event_rows = size(query.show_events, first_events);
    let events = session["indexed_rows"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| timeline_rows(session, query));
    let timeline_total = session["indexed_total"]
        .as_u64()
        .map(|n| n as usize)
        .unwrap_or(events.len());
    context.insert("prompt_page", page(prompts, 0, prompt_rows));
    context.insert(
        "prompts_more",
        &more(
            query,
            "prompts",
            prompts.len().min(prompt_rows)
                + if query.list.as_deref() == Some("prompts") {
                    query.offset.unwrap_or(0)
                } else {
                    0
                },
            session["prompt_count"]
                .as_u64()
                .map_or(prompts.len(), |n| n as usize),
        ),
    );
    context.insert("task_page", page(tasks, 0, task_rows));
    context.insert(
        "tasks_more",
        &more(
            query,
            "tasks",
            tasks.len().min(task_rows)
                + if query.list.as_deref() == Some("tasks") {
                    query.offset.unwrap_or(0)
                } else {
                    0
                },
            session["task_count"]
                .as_u64()
                .map_or(tasks.len(), |n| n as usize),
        ),
    );
    context.insert("expanded_task", &expanded);
    context.insert("timeline_page", page(&events, 0, event_rows));
    context.insert(
        "timeline_more",
        &timeline_more(
            query,
            events.len().min(event_rows)
                + if query.list.as_deref() == Some("timeline") {
                    query.offset.unwrap_or(0)
                } else {
                    0
                },
            timeline_total,
        ),
    );
    context.insert("signal_view", &signal_view(query));
    context.insert("flow_view", &flow_view(query));
    if flow_view(query) {
        context.insert("flow", &flow_lanes(session, query));
    }
    context.insert("timeline_chips", &timeline_chips(session, query));
    context.insert("order_toggle", &order_toggle(query));
    // Every planned todo of the session, newest task last, for the side column.
    let todo_rows: Vec<Value> = tasks
        .iter()
        .flat_map(|task| {
            task["todo_list"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|todo| todo["status"] != "removed")
                .map(|todo| {
                    let mut row = todo.clone();
                    row["task_id"] = task["task_id"].clone();
                    row
                })
        })
        .collect();
    context.insert(
        "todo_rows",
        &session
            .get("todo_rows")
            .cloned()
            .unwrap_or_else(|| json!(todo_rows)),
    );
    let todos_offset = query.todos_offset.unwrap_or(0);
    context.insert(
        "todos_next",
        &session_url(
            query,
            "/workflow",
            &[("todos_offset", (todos_offset + 50).to_string())],
        ),
    );
    context.insert(
        "todos_previous",
        &session_url(
            query,
            "/workflow",
            &[("todos_offset", todos_offset.saturating_sub(50).to_string())],
        ),
    );
    context.insert("todos_offset", &todos_offset);
    context.insert(
        "todos_has_next",
        &(session["verdict"]["todos_total"].as_u64().unwrap_or(0)
            > todos_offset.saturating_add(50) as u64),
    );
    context.insert(
        "named_tasks",
        &tasks.iter().filter(|t| t["name"] != "Session work").count(),
    );
    context.insert("task_filter", &query.task_id);
    context.insert("todo_filter", &query.todo_id);
    context.insert(
        "event_filters",
        &json!({"q": trimmed(&query.event_q), "category": trimmed(&query.event_category), "status": trimmed(&query.event_status)}),
    );
    context.insert("return_to", return_to(query));
}

/// Embedded templates for list fragments, which render without the page layout.
fn fragments() -> &'static tera::Tera {
    static TERA: std::sync::OnceLock<tera::Tera> = std::sync::OnceLock::new();
    TERA.get_or_init(|| {
        let mut tera = tera::Tera::default();
        tera.add_raw_templates(HOST_TEMPLATES.iter().map(|def| (def.name.0, def.source)))
            .expect("embedded templates parse");
        tera
    })
}

/// Rows for one session list, returned as `{html, more_html}` so the page can
/// append them in place. `list=task` returns one task's details instead.
fn workflow_fragment(session: &Value, query: &WorkflowQuery) -> Result<Value, String> {
    let list = query.list.as_deref().unwrap_or("");
    let offset = query.offset.unwrap_or(0);
    let mut context = Context::new();
    context.insert("selected", session);
    context.insert("return_to", return_to(query));
    context.insert("expanded_task", &Value::Null);
    context.insert(
        "named_tasks",
        &session["task_list"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["name"] != "Session work")
            .count(),
    );
    let render = |name: &str, context: &Context| {
        fragments()
            .render(name, context)
            .map_err(|error| format!("{error:?}"))
    };
    if list == "task" {
        let task = session
            .get("expanded_task")
            .or_else(|| {
                session["task_list"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|t| {
                        query
                            .task_id
                            .as_deref()
                            .is_some_and(|id| t["task_id"] == id)
                    })
            })
            .ok_or("task not found")?;
        context.insert("expanded_task", task);
        return Ok(
            json!({"html": render("audit/partials/task-detail.html", &context)?, "more_html": ""}),
        );
    }
    let (template, field, items): (&str, &str, Vec<Value>) = match list {
        "prompts" => (
            "prompt-items",
            "prompt_page",
            session["prompts"].as_array().cloned().unwrap_or_default(),
        ),
        "tasks" => (
            "task-items",
            "task_page",
            session["task_list"].as_array().cloned().unwrap_or_default(),
        ),
        "timeline" => (
            if signal_view(query) {
                "signal-items"
            } else {
                "timeline-items"
            },
            "timeline_page",
            timeline_rows(session, query),
        ),
        _ => return Err("unknown list".to_owned()),
    };
    // A list reloaded from the start (a new timeline filter) opens at its first size.
    let (_, _, step) = show_key(list);
    let first = match list {
        "timeline" if signal_view(query) => FIRST_SIGNAL,
        "timeline" => FIRST_EVENTS,
        _ => FIRST_ROWS,
    };
    let rows = page(
        &items,
        offset,
        query
            .limit
            .unwrap_or(if offset == 0 { first } else { step })
            .clamp(1, MAX_PAGE),
    );
    context.insert(field, rows);
    let shown = offset + rows.len();
    context.insert(
        "more",
        &if list == "timeline" {
            timeline_more(query, shown, items.len())
        } else {
            more(query, list, shown, items.len())
        },
    );
    Ok(json!({
        "html": render(&format!("audit/partials/{template}.html"), &context)?,
        "more_html": render("audit/partials/more.html", &context)?,
    }))
}

#[get("/workflow/items")]
async fn workflow_items(
    query: web::Query<WorkflowQuery>,
    store: web::Data<ReportStore>,
) -> impl Responder {
    if query.list.as_deref() == Some("timeline") {
        let id = query.session_id.clone();
        let offset = query.offset.unwrap_or(0);
        let first = if signal_view(&query) {
            FIRST_SIGNAL
        } else {
            FIRST_EVENTS
        };
        let limit = query
            .limit
            .unwrap_or(if offset == 0 { first } else { MORE_EVENTS })
            .clamp(1, MAX_PAGE);
        let timeline_query = query.clone().into_inner();
        let result = read_report(store, move |store| match id {
            Some(id) => stored_timeline(store, &id, &timeline_query, offset, limit),
            None => Ok(None),
        })
        .await;
        let (rows, total) = match result {
            Ok(Some(result)) => result,
            Ok(None) => {
                return HttpResponse::NotFound().json(json!({"error": "session not found"}))
            }
            Err(error) => return unavailable(error),
        };
        let mut context = Context::new();
        context.insert("timeline_page", &rows);
        context.insert(
            "more",
            &timeline_more(&query, offset.saturating_add(rows.len()), total),
        );
        let template = if signal_view(&query) {
            "signal-items"
        } else {
            "timeline-items"
        };
        return match (
            fragments().render(&format!("audit/partials/{template}.html"), &context),
            fragments().render("audit/partials/more.html", &context),
        ) {
            (Ok(html), Ok(more_html)) => {
                HttpResponse::Ok().json(json!({"html": html, "more_html": more_html}))
            }
            (Err(error), _) | (_, Err(error)) => {
                HttpResponse::BadRequest().json(json!({"error": format!("{error:?}")}))
            }
        };
    }
    if query.list.as_deref() == Some("prompts") {
        let id = query.session_id.clone();
        let offset = query.offset.unwrap_or(0);
        let limit = query
            .limit
            .unwrap_or(if offset == 0 { FIRST_ROWS } else { MORE_ROWS })
            .clamp(1, MAX_PAGE);
        let result = read_report(store, move |store| match id {
            Some(id) => store.session_prompts(&id, offset, limit),
            None => Ok(None),
        })
        .await;
        let (rows, total) = match result {
            Ok(Some(result)) => result,
            Ok(None) => {
                return HttpResponse::NotFound().json(json!({"error": "session not found"}))
            }
            Err(error) => return unavailable(error),
        };
        let mut context = Context::new();
        context.insert("prompt_page", &rows);
        context.insert(
            "more",
            &more(&query, "prompts", offset.saturating_add(rows.len()), total),
        );
        return match (
            fragments().render("audit/partials/prompt-items.html", &context),
            fragments().render("audit/partials/more.html", &context),
        ) {
            (Ok(html), Ok(more_html)) => {
                HttpResponse::Ok().json(json!({"html": html, "more_html": more_html}))
            }
            (Err(error), _) | (_, Err(error)) => {
                HttpResponse::BadRequest().json(json!({"error": format!("{error:?}")}))
            }
        };
    }
    if query.list.as_deref() == Some("tasks") {
        let id = query.session_id.clone();
        let offset = query.offset.unwrap_or(0);
        let limit = query
            .limit
            .unwrap_or(if offset == 0 { FIRST_ROWS } else { MORE_ROWS })
            .clamp(1, MAX_PAGE);
        let result = read_report(store, move |store| match id {
            Some(id) => store.session_tasks(&id, offset, limit),
            None => Ok(None),
        })
        .await;
        let (rows, total) = match result {
            Ok(Some(result)) => result,
            Ok(None) => {
                return HttpResponse::NotFound().json(json!({"error": "session not found"}))
            }
            Err(error) => return unavailable(error),
        };
        let mut context = Context::new();
        context.insert("selected", &json!({"session_id": query.session_id}));
        context.insert("return_to", return_to(&query));
        context.insert("expanded_task", &Value::Null);
        context.insert("task_page", &rows);
        context.insert(
            "more",
            &more(&query, "tasks", offset.saturating_add(rows.len()), total),
        );
        return match (
            fragments().render("audit/partials/task-items.html", &context),
            fragments().render("audit/partials/more.html", &context),
        ) {
            (Ok(html), Ok(more_html)) => {
                HttpResponse::Ok().json(json!({"html": html, "more_html": more_html}))
            }
            (Err(error), _) | (_, Err(error)) => {
                HttpResponse::BadRequest().json(json!({"error": format!("{error:?}")}))
            }
        };
    }
    let selected_id = query.session_id.clone();
    let task_id = query.task_id.clone();
    let detail_offset = query.detail_offset.unwrap_or(0);
    let selected = match read_report(store, move |store| match selected_id {
        Some(id) => store.workflow_page(&id, 2, 2, task_id.as_deref(), detail_offset),
        None => Ok(None),
    })
    .await
    {
        Ok(report) => report,
        Err(error) => return unavailable(error),
    };
    let Some(session) = selected else {
        return HttpResponse::NotFound().json(json!({"error": "session not found"}));
    };
    match workflow_fragment(&session, &query) {
        Ok(body) => HttpResponse::Ok().json(body),
        Err(error) => HttpResponse::BadRequest().json(json!({"error": error})),
    }
}

// A runtime custom icon takes priority; Arc branding is embedded for asset-free deployments.
fn favicon_response(custom: &std::path::Path) -> HttpResponse {
    let (content_type, body) = match std::fs::read(custom) {
        Ok(bytes) if !bytes.is_empty() => ("image/x-icon", bytes),
        _ => ("image/png", ARC_ICON.to_vec()),
    };
    HttpResponse::Ok()
        .content_type(content_type)
        .insert_header(("Cache-Control", "public, max-age=300"))
        .body(body)
}

#[get("/favicon.ico")]
async fn favicon() -> impl Responder {
    favicon_response(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("public/favicon.ico"))
}

#[get("/public/omarchy-icon.png")]
async fn omarchy_favicon() -> impl Responder {
    HttpResponse::Ok()
        .content_type("image/png")
        .insert_header(("Cache-Control", "public, max-age=300"))
        .body(OMARCHY_ICON)
}

#[get("/public/styles.css")]
async fn stylesheet() -> impl Responder {
    HttpResponse::Ok()
        .content_type("text/css; charset=utf-8")
        .insert_header(("Cache-Control", "public, max-age=300"))
        .body(STYLESHEET)
}

#[get("/public/board.js")]
async fn board_script() -> impl Responder {
    asset("text/javascript; charset=utf-8", BOARD_SCRIPT)
}

#[get("/public/board.css")]
async fn board_stylesheet() -> impl Responder {
    asset("text/css; charset=utf-8", BOARD_STYLESHEET)
}

#[get("/public/board-page.js")]
async fn board_page_script() -> impl Responder {
    asset("text/javascript; charset=utf-8", BOARD_PAGE_SCRIPT)
}

#[get("/public/workbench.js")]
async fn workbench_script() -> impl Responder {
    asset("text/javascript; charset=utf-8", WORKBENCH_SCRIPT)
}

fn asset(content_type: &'static str, body: &'static str) -> HttpResponse {
    HttpResponse::Ok()
        .content_type(content_type)
        .insert_header(("Cache-Control", "public, max-age=300"))
        .body(body)
}

fn project_not_found() -> HttpResponse {
    HttpResponse::NotFound()
        .content_type("text/plain; charset=utf-8")
        .body("No registered harness project has this id.")
}

fn no_store_json(status: StatusCode, body: &Value) -> HttpResponse {
    HttpResponse::build(status)
        .insert_header(("Cache-Control", "no-store"))
        .json(body)
}

/// `GET /projects`: the Architecture page, every project the board CLI lists
/// with its board state. Each project's board is reached from here.
#[get("/projects")]
async fn projects_page(
    request: HttpRequest,
    session: Session,
    registry: web::Data<UiRegistry>,
) -> impl Responder {
    let boards = Boards::for_request(&request);
    let rows = boards.clone().list().await;
    let removed = boards.removed().await;
    let (groups, hidden_worktrees) = group_projects(&request, rows.as_slice()).await;
    let shown: usize = groups
        .iter()
        .map(|group| {
            group["worktrees"].as_array().map_or(0, Vec::len)
                + usize::from(!group["main"].is_null())
        })
        .sum();
    let mut context = Context::new();
    context.insert("groups", &groups);
    context.insert("project_count", &shown);
    context.insert("hidden_worktrees", &hidden_worktrees);
    context.insert("removed_projects", &removed);
    render(
        &registry,
        &request,
        &session,
        "audit/projects.html",
        "Architecture",
        context,
        vec![
            Breadcrumb::link("Workbench", "/"),
            Breadcrumb::current("Architecture"),
        ],
    )
    .await
}

/// Main folders as top rows, each with the worktrees under it that this
/// requester owns. Worktrees owned by someone else are counted, never listed.
/// A worktree whose main folder is not listed stands on its own.
async fn group_projects(request: &HttpRequest, rows: &[Value]) -> (Vec<Value>, usize) {
    let check = OwnerCheck::for_request(request);
    let requester = OwnerCheck::who(request);
    let mut verdicts: std::collections::HashMap<Owner, bool> = std::collections::HashMap::new();
    let mut hidden = 0;
    let mut visible_worktrees: Vec<&Value> = Vec::new();
    for row in rows.iter().filter(|row| row["kind"] == "worktree") {
        let allowed = match row.get("owner").and_then(Owner::from_json) {
            None => false,
            Some(owner) => match verdicts.get(&owner) {
                Some(verdict) => *verdict,
                None => {
                    let verdict = check.clone().allows(requester.clone(), owner.clone()).await;
                    verdicts.insert(owner, verdict);
                    verdict
                }
            },
        };
        if allowed {
            visible_worktrees.push(row);
        } else {
            hidden += 1;
        }
    }
    let mains: Vec<&Value> = rows
        .iter()
        .filter(|row| row["kind"] != "worktree")
        .collect();
    let mut groups: Vec<Value> = mains
        .iter()
        .map(|main| {
            let children: Vec<&&Value> = visible_worktrees
                .iter()
                .filter(|wt| wt["parent"] == main["id"])
                .collect();
            json!({"main": main, "worktrees": children})
        })
        .collect();
    for wt in visible_worktrees
        .iter()
        .filter(|wt| !mains.iter().any(|main| wt["parent"] == main["id"]))
    {
        groups.push(json!({"main": null, "worktrees": [wt]}));
    }
    (groups, hidden)
}

/// The one answer for an unknown session and for a session that is not the
/// requester's, so a 404 never says which it was.
fn session_not_found(json_body: bool) -> HttpResponse {
    if json_body {
        no_store_json(StatusCode::NOT_FOUND, &json!({"error": "not found"}))
    } else {
        HttpResponse::NotFound()
            .insert_header(("Cache-Control", "no-store"))
            .content_type("text/plain; charset=utf-8")
            .body("Not found.")
    }
}

/// The focus document of a session, only when the requester owns it.
async fn owned_focus(
    request: &HttpRequest,
    raw_id: &str,
    raw_key: &str,
) -> Result<(TargetId, SessionKey, Value), Option<String>> {
    let (Some(id), Some(key)) = (TargetId::parse(raw_id), SessionKey::parse(raw_key)) else {
        return Err(None);
    };
    match Boards::for_request(request)
        .focus(id.clone(), key.clone())
        .await
    {
        Outcome::Json(document) => {
            let owner = document
                .get("session")
                .and_then(|session| session.get("owner"))
                .and_then(Owner::from_json);
            let allowed = match owner {
                Some(owner) => {
                    OwnerCheck::for_request(request)
                        .allows(OwnerCheck::who(request), owner)
                        .await
                }
                None => false,
            };
            if allowed {
                Ok((id, key, document))
            } else {
                Err(None)
            }
        }
        Outcome::NotMapped | Outcome::UnknownTarget => Err(None),
        Outcome::Failed(error) => Err(Some(error)),
    }
}

/// `GET /projects/{id}/sessions/{key}`: one session's focused board. Only the owner gets a page.
#[get("/projects/{id}/sessions/{key}")]
async fn session_page(
    request: HttpRequest,
    session: Session,
    path: web::Path<(String, String)>,
    registry: web::Data<UiRegistry>,
) -> impl Responder {
    let (raw_id, raw_key) = path.into_inner();
    let (id, key, focus) = match owned_focus(&request, &raw_id, &raw_key).await {
        Ok(found) => found,
        Err(None) => return session_not_found(false),
        Err(Some(error)) => {
            tracing::warn!(%error, "session focus failed");
            return HttpResponse::BadGateway()
                .content_type("text/plain; charset=utf-8")
                .body("The board CLI failed.");
        }
    };
    let text = |value: &Value, key: &str| value[key].as_str().map(str::to_owned);
    let board_target = text(&focus, "board_target")
        .and_then(|raw| TargetId::parse(&raw))
        .unwrap_or_else(|| id.clone());
    let repo_id = text(&focus, "parent")
        .and_then(|raw| TargetId::parse(&raw))
        .unwrap_or_else(|| board_target.clone());
    let rows = Boards::for_request(&request).list().await;
    let repo_name = rows
        .iter()
        .find(|row| row["id"] == repo_id.as_str())
        .and_then(|row| row["name"].as_str().map(str::to_owned))
        .unwrap_or_else(|| display_name(repo_id.as_str()).to_owned());
    let branch = text(&focus["session"], "branch").unwrap_or_default();
    let mut context = Context::new();
    context.insert("session_target", id.as_str());
    context.insert("session_key", key.as_str());
    context.insert("board_target", board_target.as_str());
    context.insert("repo_id", repo_id.as_str());
    context.insert("repo_name", &repo_name);
    context.insert("branch", &branch);
    context.insert("is_worktree", &!focus["parent"].is_null());
    context.insert("workspace_class", "workspace--board");
    render(
        &registry,
        &request,
        &session,
        "audit/session.html",
        &format!("{branch} · {repo_name}"),
        context,
        Vec::new(),
    )
    .await
}

/// `GET /projects/{id}/sessions/{key}/focus.json`: the focus document, owner only.
#[get("/projects/{id}/sessions/{key}/focus.json")]
async fn session_focus_json(
    request: HttpRequest,
    path: web::Path<(String, String)>,
) -> impl Responder {
    let (raw_id, raw_key) = path.into_inner();
    match owned_focus(&request, &raw_id, &raw_key).await {
        Ok((_, _, document)) => no_store_json(StatusCode::OK, &document),
        Err(None) => session_not_found(true),
        Err(Some(error)) => {
            tracing::warn!(%error, "session focus failed");
            no_store_json(
                StatusCode::BAD_GATEWAY,
                &json!({"error": "the board CLI failed"}),
            )
        }
    }
}

/// `GET /projects/{id}/board`: the page shell; `board-page.js` loads the data.
#[get("/projects/{id}/board")]
async fn board_page(
    request: HttpRequest,
    session: Session,
    path: web::Path<String>,
    registry: web::Data<UiRegistry>,
) -> impl Responder {
    let Some(id) = TargetId::parse(&path) else {
        return project_not_found();
    };
    let boards = Boards::for_request(&request);
    let listed = boards
        .clone()
        .list()
        .await
        .iter()
        .find(|row| row["id"] == id.as_str())
        .cloned();
    // The list holds recent projects only; any other registered target still has a page.
    let project = match listed {
        Some(row) => row,
        None => match boards.query(Query::Show, id.clone()).await {
            Outcome::UnknownTarget => return project_not_found(),
            Outcome::Json(_) => {
                json!({"id": id.as_str(), "name": display_name(id.as_str()), "state": "ready", "label": "ready"})
            }
            _ => {
                json!({"id": id.as_str(), "name": display_name(id.as_str()), "state": "none", "label": "not mapped"})
            }
        },
    };
    let name = project["name"].as_str().unwrap_or(id.as_str()).to_owned();
    let mut context = Context::new();
    context.insert("project", &project);
    context.insert("workspace_class", "workspace--board");
    render(
        &registry,
        &request,
        &session,
        "audit/board.html",
        &format!("{name} · Architecture"),
        context,
        Vec::new(),
    )
    .await
}

#[derive(Debug, Deserialize)]
pub struct CsrfForm {
    #[serde(default)]
    csrf_token: String,
}

/// `POST /projects/{id}/remove`: hide a project from the Architecture list and
/// stop mapping it. Its stored board is kept, so a restore shows it again.
#[post("/projects/{id}/remove")]
async fn remove_project(
    request: HttpRequest,
    session: Session,
    path: web::Path<String>,
    form: web::Form<CsrfForm>,
) -> impl Responder {
    change_project(&request, &session, &path, &form.csrf_token, true).await
}

/// `POST /projects/{id}/restore`: put a removed project back in the list.
#[post("/projects/{id}/restore")]
async fn restore_project(
    request: HttpRequest,
    session: Session,
    path: web::Path<String>,
    form: web::Form<CsrfForm>,
) -> impl Responder {
    change_project(&request, &session, &path, &form.csrf_token, false).await
}

async fn change_project(
    request: &HttpRequest,
    session: &Session,
    raw_id: &str,
    csrf_token: &str,
    removed: bool,
) -> HttpResponse {
    if !arc_web::helpers::csrf::validate_csrf_token(session, csrf_token) {
        return HttpResponse::Forbidden()
            .content_type("text/plain; charset=utf-8")
            .body("The form expired; reload the page and try again.");
    }
    let Some(id) = TargetId::parse(raw_id) else {
        return project_not_found();
    };
    match Boards::for_request(request).set_removed(id, removed).await {
        Outcome::Json(_) => HttpResponse::SeeOther()
            .insert_header(("Location", "/projects"))
            .finish(),
        Outcome::UnknownTarget | Outcome::NotMapped => project_not_found(),
        Outcome::Failed(error) => {
            tracing::warn!(%error, removed, "board remove or restore failed");
            HttpResponse::BadGateway()
                .content_type("text/plain; charset=utf-8")
                .body(format!("The board CLI failed: {error}"))
        }
    }
}

#[get("/projects/{id}/board.json")]
async fn board_json(request: HttpRequest, path: web::Path<String>) -> impl Responder {
    board_query(&request, &path, Query::Show).await
}

#[get("/projects/{id}/state.json")]
async fn board_state_json(request: HttpRequest, path: web::Path<String>) -> impl Responder {
    board_query(&request, &path, Query::State).await
}

#[get("/projects/{id}/overlay.json")]
async fn board_overlay_json(request: HttpRequest, path: web::Path<String>) -> impl Responder {
    board_query(&request, &path, Query::Overlay).await
}

/// `android-terminal` from `android-terminal-dfd9fce7b1a1`: target ids end in a 12-hex hash.
fn display_name(id: &str) -> &str {
    match id.rsplit_once('-') {
        Some((name, hash))
            if !name.is_empty()
                && hash.len() == 12
                && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) =>
        {
            name
        }
        _ => id,
    }
}

/// Pass one CLI document through unchanged. Invalid ids never reach the CLI.
async fn board_query(request: &HttpRequest, raw_id: &str, query: Query) -> HttpResponse {
    let Some(id) = TargetId::parse(raw_id) else {
        return no_store_json(StatusCode::NOT_FOUND, &json!({"error": "unknown project"}));
    };
    match Boards::for_request(request).query(query, id).await {
        Outcome::Json(document) => no_store_json(StatusCode::OK, &document),
        Outcome::NotMapped => no_store_json(StatusCode::NOT_FOUND, &json!({"error": "not mapped"})),
        Outcome::UnknownTarget => {
            no_store_json(StatusCode::NOT_FOUND, &json!({"error": "unknown project"}))
        }
        Outcome::Failed(error) => {
            tracing::warn!(%error, ?query, "board CLI query failed");
            no_store_json(StatusCode::BAD_GATEWAY, &json!({"error": error}))
        }
    }
}

// ---------- issue agents ----------

fn agents_error(status: StatusCode, code: &str, message: &str) -> HttpResponse {
    no_store_json(
        status,
        &json!({"error": {"code": code, "message": message}}),
    )
}

fn unknown_job() -> HttpResponse {
    agents_error(StatusCode::NOT_FOUND, "not_found", "unknown project or job")
}

fn csrf_rejected() -> HttpResponse {
    agents_error(
        StatusCode::FORBIDDEN,
        "csrf",
        "The form expired; reload the page and try again.",
    )
}

fn agents_reply(reply: Reply, ok: StatusCode) -> HttpResponse {
    match reply {
        Reply::Json(document) => no_store_json(ok, &document),
        Reply::Error(status, body) => {
            if status == StatusCode::BAD_GATEWAY {
                tracing::warn!(%body, "signals job CLI failed");
            }
            no_store_json(status, &body)
        }
    }
}

/// `(state label, chip class)` for a job, the same on the board and the Agents page.
fn job_chip(job: &Value) -> (&'static str, &'static str) {
    match (job["status"].as_str(), job["owner"].as_str()) {
        (Some("running"), _) if job["stopping"].is_string() => ("Stopping", "run"),
        // Observation closes taken-over jobs too; how they ended matters more than who held them.
        (Some("ended"), _) => ("Ended", "end"),
        (Some("diagnosed"), _) => ("Diagnosis ready", "ok"),
        (Some(_), Some("you")) => ("Yours", "you"),
        (Some("queued"), _) => ("Queued", ""),
        (Some("running"), _) => ("Analyzing", "run"),
        (Some("stopped"), _) => ("Stopped", "warn"),
        (Some("failed"), _) => ("Failed", "hot"),
        (Some("detached"), _) => ("Detached", "hot"),
        _ => ("Unknown", ""),
    }
}

/// An unfinished job whose session has been quiet longer than this is flagged.
const ACTIVITY_STALE_SECONDS: i64 = 10 * 60;
/// The signals service ticks at least every 30 s; past this it is called stale.
const TICK_STALE_SECONDS: i64 = 2 * 60;

fn stamp(value: &Value) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|t| t.with_timezone(&chrono::Utc))
}

/// The CLI's own clock for a `jobs list` document, so ages do not depend on this process.
fn listed_at(document: &Value) -> chrono::DateTime<chrono::Utc> {
    stamp(&document["generated_at"]).unwrap_or_else(chrono::Utc::now)
}

fn unfinished(job: &Value) -> bool {
    matches!(job["status"].as_str(), Some("queued" | "running"))
}

/// "no activity for N min" for an unfinished job quiet past the limit.
fn quiet_note(job: &Value, now: chrono::DateTime<chrono::Utc>) -> Option<String> {
    let quiet = (now - stamp(&job["last_activity_at"])?).num_seconds();
    (unfinished(job) && quiet > ACTIVITY_STALE_SECONDS)
        .then(|| format!("no activity for {} min", quiet / 60))
}

/// The banner shown when the signals service has stopped observing jobs.
fn runner_stale(document: &Value) -> Option<String> {
    let now = listed_at(document);
    match stamp(&document["runner"]["ticked_at"]) {
        Some(at) => {
            let age = (now - at).num_seconds();
            (age > TICK_STALE_SECONDS).then(|| format!(
                "The signals service has not checked issue agents for {} min, so job states may be out of date. Is harness-signals running?",
                age / 60
            ))
        }
        None => document["jobs"]
            .as_array()
            .is_some_and(|jobs| jobs.iter().any(unfinished))
            .then(|| "The signals service has never checked issue agents on this machine, so unfinished jobs are not being observed. Is harness-signals running?".to_owned()),
    }
}

/// One Agents page row: display strings only, every id re-validated before it goes in a link.
fn agent_row(job: &Value, now: chrono::DateTime<chrono::Utc>) -> Option<Value> {
    let target = TargetId::parse(job["target_id"].as_str()?)?;
    let fingerprint = Fingerprint::parse(job["fingerprint"].as_str()?)?;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let (label, class) = job_chip(job);
    let session = text(&job["session_id"]);
    let short = |value: &str, keep: usize| {
        if value.chars().count() > keep {
            format!("{}…", value.chars().take(keep).collect::<String>())
        } else {
            value.to_owned()
        }
    };
    let worktree = text(&job["worktree"]["path"]);
    let tail: String = worktree
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .chars()
        .take(12)
        .collect();
    Some(json!({
        "target": target.as_str(),
        "project": display_name(target.as_str()),
        "fingerprint": fingerprint.as_str(),
        "fp8": &fingerprint.as_str()[..8],
        "card": text(&job["card_id"]),
        "issue": text(&job["issue_title"]),
        "issue_key": text(&job["issue_key"]),
        "state_label": label,
        "state_class": class,
        "agent": text(&job["agent"]),
        "session": if session.is_empty() { "—".to_owned() } else { short(&session, 8) },
        "session_full": session,
        "worktree": if worktree.is_empty() { "—".to_owned() } else { format!("…/{tail}") },
        "worktree_full": worktree,
        "branch": text(&job["worktree"]["branch"]),
        "machine": text(&job["machine"]),
        "launcher": text(&job["launcher"]),
        "updated_at": text(&job["updated_at"]),
        "has_diagnosis": job["has_diagnosis"] == true,
        "error": text(&job["error"]),
        "quiet": quiet_note(job, now),
    }))
}

/// `GET /agents`: this machine's issue-agent jobs across every project.
#[get("/agents")]
async fn agents_page(
    request: HttpRequest,
    session: Session,
    registry: web::Data<UiRegistry>,
) -> impl Responder {
    let (rows, error, stale) = match Agents::for_request(&request).list(None).await {
        Reply::Json(document) => {
            let now = listed_at(&document);
            (
                document["jobs"]
                    .as_array()
                    .map(|jobs| {
                        jobs.iter()
                            .filter_map(|j| agent_row(j, now))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default(),
                None,
                runner_stale(&document),
            )
        }
        Reply::Error(status, body) => {
            tracing::warn!(%status, %body, "agents list failed");
            let message = body["error"]["message"]
                .as_str()
                .unwrap_or("the signals job CLI failed")
                .to_owned();
            (Vec::new(), Some(message), None)
        }
    };
    let mut context = Context::new();
    context.insert("jobs", &rows);
    context.insert("agents_error", &error);
    context.insert("runner_stale", &stale);
    render(
        &registry,
        &request,
        &session,
        "audit/agents.html",
        "Agents",
        context,
        vec![
            Breadcrumb::link("Workbench", "/"),
            Breadcrumb::current("Agents"),
        ],
    )
    .await
}

#[derive(Debug, Default, Deserialize)]
pub struct AgentsQuery {
    target: Option<String>,
}

/// `GET /agents.json`: `{jobs, generated_at}`, optionally for one project.
#[get("/agents.json")]
async fn agents_json(request: HttpRequest, query: web::Query<AgentsQuery>) -> impl Responder {
    let target = match query.target.as_deref() {
        None | Some("") => None,
        Some(raw) => match TargetId::parse(raw) {
            Some(id) => Some(id),
            None => return unknown_job(),
        },
    };
    agents_reply(
        Agents::for_request(&request).list(target).await,
        StatusCode::OK,
    )
}

/// `GET /projects/{id}/agents/{fingerprint}.json`: the job, its diagnosis and viewer state.
#[get("/projects/{id}/agents/{file}")]
async fn agent_job_json(request: HttpRequest, path: web::Path<(String, String)>) -> impl Responder {
    let (raw_id, file) = path.into_inner();
    let (Some(id), Some(job)) = (
        TargetId::parse(&raw_id),
        file.strip_suffix(".json").and_then(Fingerprint::parse),
    ) else {
        return unknown_job();
    };
    agents_reply(
        Agents::for_request(&request).show(id, job).await,
        StatusCode::OK,
    )
}

#[derive(Debug, Deserialize)]
pub struct AnalyzeForm {
    #[serde(default)]
    csrf_token: String,
    #[serde(default)]
    issue_key: String,
    #[serde(default)]
    card_id: String,
    #[serde(default)]
    reanalyze: Option<String>,
}

/// `POST /projects/{id}/agents`: queue Analyze for one issue on one card.
/// 202 when this request queued it, 200 when the job already existed.
#[post("/projects/{id}/agents")]
async fn analyze_issue(
    request: HttpRequest,
    session: Session,
    path: web::Path<String>,
    form: web::Form<AnalyzeForm>,
) -> impl Responder {
    if !arc_web::helpers::csrf::validate_csrf_token(&session, &form.csrf_token) {
        return csrf_rejected();
    }
    let Some(id) = TargetId::parse(&path) else {
        return unknown_job();
    };
    let (Some(issue), Some(card)) = (
        agents::form_word(&form.issue_key),
        agents::form_word(&form.card_id),
    ) else {
        return agents_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid",
            "issue_key and card_id are required",
        );
    };
    let reanalyze = matches!(form.reanalyze.as_deref(), Some("1" | "true" | "on" | "yes"));
    match Agents::for_request(&request)
        .analyze(id, issue, card, reanalyze)
        .await
    {
        Reply::Json(document) => {
            let status = if document["created"] == true {
                StatusCode::ACCEPTED
            } else {
                StatusCode::OK
            };
            no_store_json(status, &document)
        }
        other => agents_reply(other, StatusCode::OK),
    }
}

async fn job_action(
    request: &HttpRequest,
    session: &Session,
    raw_id: &str,
    raw_job: &str,
    action: Option<Action>,
    csrf_token: &str,
) -> HttpResponse {
    if !arc_web::helpers::csrf::validate_csrf_token(session, csrf_token) {
        return csrf_rejected();
    }
    let (Some(id), Some(job), Some(action)) =
        (TargetId::parse(raw_id), Fingerprint::parse(raw_job), action)
    else {
        return unknown_job();
    };
    agents_reply(
        Agents::for_request(request).act(action, id, job).await,
        StatusCode::OK,
    )
}

/// `POST /projects/{id}/agents/{fingerprint}/stop|takeover|handback`.
#[post("/projects/{id}/agents/{job}/{action}")]
async fn agent_action(
    request: HttpRequest,
    session: Session,
    path: web::Path<(String, String, String)>,
    form: web::Form<CsrfForm>,
) -> impl Responder {
    let (id, job, action) = path.into_inner();
    let action = Action::parse(&action)
        .filter(|a| matches!(a, Action::Stop | Action::Takeover | Action::Handback));
    job_action(&request, &session, &id, &job, action, &form.csrf_token).await
}

/// `POST /projects/{id}/agents/{fingerprint}/difit/start|stop`.
#[post("/projects/{id}/agents/{job}/difit/{verb}")]
async fn agent_difit(
    request: HttpRequest,
    session: Session,
    path: web::Path<(String, String, String)>,
    form: web::Form<CsrfForm>,
) -> impl Responder {
    let (id, job, verb) = path.into_inner();
    let action = Action::parse(&format!("difit/{verb}"));
    job_action(&request, &session, &id, &job, action, &form.csrf_token).await
}

/// `GET /projects/{id}/agents/{fingerprint}/difit`: to the job's diff viewer on
/// loopback, only while the service reports it running.
#[get("/projects/{id}/agents/{job}/difit")]
async fn agent_difit_open(
    request: HttpRequest,
    path: web::Path<(String, String)>,
) -> impl Responder {
    let (raw_id, raw_job) = path.into_inner();
    let (Some(id), Some(job)) = (TargetId::parse(&raw_id), Fingerprint::parse(&raw_job)) else {
        return unknown_job();
    };
    match Agents::for_request(&request).show(id, job).await {
        Reply::Json(shown) => match agents::difit_url(&shown) {
            Some(url) => HttpResponse::SeeOther()
                .insert_header(("Location", url))
                .insert_header(("Cache-Control", "no-store"))
                .finish(),
            None => agents_error(
                StatusCode::NOT_FOUND,
                "not_running",
                "The diff viewer is not running; start it from the job panel.",
            ),
        },
        other => agents_reply(other, StatusCode::OK),
    }
}

pub fn config(cfg: &mut web::ServiceConfig) {
    cfg.service(orchestration_page);
    cfg.service(workbench)
        .service(event_log)
        .service(workflow_page)
        .service(workflow_items)
        .service(projects_page)
        .service(remove_project)
        .service(restore_project)
        .service(board_page)
        .service(session_page)
        .service(session_focus_json)
        .service(board_json)
        .service(board_state_json)
        .service(board_overlay_json)
        .service(agents_page)
        .service(agents_json)
        .service(agent_difit_open)
        .service(agent_job_json)
        .service(analyze_issue)
        .service(agent_difit)
        .service(agent_action)
        .service(stylesheet)
        .service(board_script)
        .service(board_stylesheet)
        .service(board_page_script)
        .service(workbench_script)
        .service(favicon)
        .service(omarchy_favicon);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[actix_web::test]
    async fn favicon_uses_arc_until_a_custom_icon_is_available() {
        use actix_web::{body::to_bytes, test, App};
        let directory =
            std::env::temp_dir().join(format!("audit-favicon-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let custom = directory.join("favicon.ico");
        let app = test::init_service(App::new().route(
            "/favicon.ico",
            web::get().to(move || {
                let path = custom.clone();
                async move { favicon_response(&path) }
            }),
        ))
        .await;
        for bytes in [None, Some(Vec::new()), Some(vec![0, 0, 1, 0, 1, 0])] {
            let expected = bytes.clone().filter(|value| !value.is_empty());
            if let Some(bytes) = bytes {
                std::fs::write(directory.join("favicon.ico"), bytes).unwrap();
            }
            let response = test::call_service(
                &app,
                test::TestRequest::get().uri("/favicon.ico").to_request(),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                response.headers().get("content-type").unwrap(),
                if expected.is_some() {
                    "image/x-icon"
                } else {
                    "image/png"
                }
            );
            let body = to_bytes(response.into_body()).await.unwrap();
            assert_eq!(body.as_ref(), expected.as_deref().unwrap_or(ARC_ICON));
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[actix_web::test]
    async fn favicon_routes_serve_arc_as_primary_and_omarchy_only_as_fallback() {
        use actix_web::{body::to_bytes, test, App};
        let app = test::init_service(App::new().configure(config)).await;
        for (uri, expected) in [
            ("/favicon.ico?v=arc2", ARC_ICON),
            ("/public/omarchy-icon.png", OMARCHY_ICON),
        ] {
            let response =
                test::call_service(&app, test::TestRequest::get().uri(uri).to_request()).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers().get("content-type").unwrap(), "image/png");
            assert_eq!(
                to_bytes(response.into_body()).await.unwrap().as_ref(),
                expected
            );
        }
        assert_ne!(ARC_ICON, OMARCHY_ICON);
    }

    #[test]
    fn arc_favicon_has_an_alpha_channel_instead_of_a_background() {
        // IHDR colour type sits at byte 25 of a PNG; 6 is RGBA.
        assert_eq!(&ARC_ICON[1..4], b"PNG");
        assert_eq!(&ARC_ICON[12..16], b"IHDR");
        assert_eq!(ARC_ICON[25], 6);
    }

    fn checkpoint(
        call: &str,
        family: &str,
        baseline: &str,
        recommendation: &str,
        at: i64,
    ) -> Value {
        json!({
            "id": format!("cp-{call}"),
            "event_type": "jev.checkpoint",
            "recorded_at_us": at,
            "payload": {
                "call_id": call,
                "family": family,
                "question_version": "v1",
                "policy_version": "shadow-1",
                "model_requested": "jev-1.13.0",
                "model_returned": "jev-1.13.0",
                "baseline_action": baseline,
                "recommendation": recommendation,
                "recommendation_confidence": 0.3299999999999996,
                "jev_latency_ms": 210,
                "jev_input_tokens": 500,
                "jev_output_tokens": 60
            }
        })
    }

    fn outcome(call: &str, outcome: &str, at: i64) -> Value {
        json!({
            "id": format!("out-{call}"),
            "event_type": "jev.checkpoint_outcome",
            "recorded_at_us": at,
            "payload": {"call_id": call, "family": "evidence_assessment", "outcome": outcome}
        })
    }

    #[test]
    fn client_calendar_handles_midnight_dst_and_keeps_stored_instants() {
        let timezone = chrono_tz::America::New_York;
        assert_eq!(
            local_activity_date("2026-03-08T04:30:00Z", timezone),
            "2026-03-07"
        );
        assert_eq!(
            local_activity_date("2026-03-08T07:30:00Z", timezone),
            "2026-03-08"
        );
        let micros = |value: &str| {
            DateTime::parse_from_rfc3339(value)
                .unwrap()
                .timestamp_micros()
        };
        let rows = vec![
            checkpoint("a", "test", "run", "run", micros("2026-03-08T04:30:00Z")),
            checkpoint("b", "test", "run", "run", micros("2026-03-08T07:30:00Z")),
            outcome("a", "correct", micros("2026-03-08T08:00:00Z")),
            outcome("b", "correct", micros("2026-03-08T08:01:00Z")),
        ];
        let original = rows.clone();
        let chart = confidence_chart(&local_confidence_days(&rows, false, timezone));
        assert_eq!(chart["points"][0]["date"], "2026-03-07");
        assert_eq!(chart["points"][1]["date"], "2026-03-08");
        assert_eq!(rows, original);
        let sessions = vec![directory_fixture("s", "2026-10-02", "Codex", false)];
        let query = WorkflowQuery {
            since: Some("2026-10-01".into()),
            until: Some("2026-10-01".into()),
            timezone: Some("America/New_York".into()),
            ..Default::default()
        };
        assert_eq!(session_directory(&sessions, &query)["total"], 1);
        assert_eq!(
            session_directory(
                &sessions,
                &WorkflowQuery {
                    timezone: Some("Asia/Kolkata".into()),
                    ..query
                }
            )["total"],
            0
        );
        let before = DateTime::parse_from_rfc3339("2026-03-08T06:59:00Z")
            .unwrap()
            .with_timezone(&timezone);
        let after = DateTime::parse_from_rfc3339("2026-03-08T07:00:00Z")
            .unwrap()
            .with_timezone(&timezone);
        assert_eq!(before.format("%H:%M %Z").to_string(), "01:59 EST");
        assert_eq!(after.format("%H:%M %Z").to_string(), "03:00 EDT");
    }

    #[test]
    fn timezone_cookie_is_validated() {
        use actix_web::{cookie::Cookie, test::TestRequest};
        let request = TestRequest::default()
            .cookie(Cookie::new("audit_timezone", "Asia/Kolkata"))
            .to_http_request();
        assert_eq!(client_timezone(&request), chrono_tz::Asia::Kolkata);
        let invalid = TestRequest::default()
            .cookie(Cookie::new("audit_timezone", "invalid"))
            .to_http_request();
        assert_eq!(client_timezone(&invalid), chrono_tz::UTC);
    }

    #[test]
    fn host_templates_form_a_valid_registry() {
        let registry = UiRegistry::build(Some(&host()), &[contribution()])
            .expect("templates parse")
            .expect("host registered");
        assert_eq!(registry.admin_layout().0, "layouts/admin.html");
    }

    #[test]
    fn totals_follow_the_grouped_summary() {
        let rows = vec![
            checkpoint("a", "evidence_assessment", "run", "run", 1),
            checkpoint("b", "evidence_assessment", "run", "fix", 2),
            checkpoint("c", "handoff_assessment", "go", "hold", 3),
            outcome("a", "correct", 4),
            outcome("b", "over_escalated", 5),
        ];
        let summary = grouped::checkpoint_groups(&rows, false);
        let totals = totals(rows.len(), &summary);
        assert_eq!(totals["events"], 5);
        assert_eq!(totals["checkpoints"], 3);
        assert_eq!(totals["labeled"], 2);
        assert_eq!(totals["unlabeled"], 1);
        assert_eq!(totals["correct"], 1);
        assert_eq!(totals["accuracy_percent"], 50);
    }

    #[test]
    fn event_rows_flatten_payload_fields_and_format_time() {
        let row = event_row(&checkpoint(
            "abc",
            "evidence_assessment",
            "run",
            "fix",
            1_790_629_585_000_000,
        ));
        assert_eq!(row["family"], "evidence_assessment");
        assert_eq!(row["baseline_action"], "run");
        assert_eq!(row["recommendation"], "fix");
        assert_eq!(row["recorded_at"], "2026-09-28 21:06:25Z");
        assert_eq!(row["latency_ms"], 210);
        let route = event_row(&json!({
            "event_type": "jev.route",
            "recorded_at_us": 0,
            "payload": {"recommendation": "default", "observed_recommendation": "reasoning_model"}
        }));
        assert_eq!(route["recommendation"], "reasoning_model");
        let labeled = event_row(&json!({
            "event_type": "jev.checkpoint_outcome",
            "recorded_at_us": 0,
            "payload": {"baseline_action": "retry_same_command", "action_taken": "change_approach", "outcome": "correct"}
        }));
        assert_eq!(labeled["recommendation"], "change_approach");
        assert_eq!(labeled["outcome"], "correct");
        assert_eq!(route["recorded_at"], "1970-01-01 00:00:00Z");
    }

    #[test]
    fn timestamps_handle_leap_years_and_negatives() {
        assert_eq!(
            format_timestamp(951_782_400_000_000),
            "2000-02-29 00:00:00Z"
        );
        assert_eq!(format_timestamp(-1_000_000), "1969-12-31 23:59:59Z");
    }

    #[test]
    fn workbench_renders_summary_tables_with_the_arc_layout() {
        let rows = vec![
            checkpoint(
                "a",
                "evidence_assessment",
                "run_full_verification",
                "run_full_verification",
                1,
            ),
            outcome("a", "correct", 2),
            json!({
                "id": "r1", "event_type": "jev.route", "recorded_at_us": 3,
                "payload": {"call_id": "r1", "source": "typesafe", "routing_mode": "shadow",
                            "model_requested": "jev-1.13.0", "model_returned": "jev-1.13.0",
                            "observed_recommendation": "reasoning_model", "jev_latency_ms": 190}
            }),
        ];
        let html = render_workbench(&rows);
        assert!(html.contains("Audit workbench"));
        assert!(html.contains("evidence_assessment"));
        assert!(!html.contains("run_full_verification-&gt;run_full_verification"));
        assert!(html.contains("reasoning_model"));
        assert!(html.contains("class=\"workbench\""));
        assert!(html.contains("Harness hooks"));
        assert!(html.contains("Save and apply hook settings"));
        assert!(html.contains("/api/hooks/settings"));
        // The depth switch starts off and is sent on save, so saving keeps it.
        assert!(html.contains("id=\"hook-jev-depth\"><span>"));
        assert!(html.contains("'jev_handoff','jev_depth'];"));
        assert!(html.contains("/public/styles.css"));
        assert!(html.contains("<script src=\"/public/workbench.js\"></script>"));
        assert!(html.contains("data-rail-toggle"));
        assert!(html.contains("rel=\"icon\" href=\"/favicon.ico?v=arc2\""));
        assert!(html.contains("Harness audit"));
        assert!(
            html.contains(">0.33<"),
            "median confidence is rounded for display"
        );
        assert!(!html.contains("0.3299999"));
        let chart = html
            .find("Jev confidence over time")
            .expect("chart panel renders");
        assert!(
            chart < html.find("metric-grid").unwrap(),
            "chart sits above the metric grid"
        );
        assert!(html.contains("<path class=\"chart__line\" d=\"M356.0,131.2\"/>"));
        assert!(html.contains("1970-01-01: 33.0% mean confidence (1 samples)"));
    }

    #[test]
    fn workbench_confidence_is_visible_without_labels_and_has_no_comparison_columns() {
        let mut row = checkpoint("a", "test", "baseline_only", "jev_choice", 1);
        row["payload"]["recommendation_confidence"] = json!(0);
        let html = render_workbench(&[row.clone()]);
        assert!(html.contains("1970-01-01: 0.0% mean confidence (1 samples)"));
        assert!(html.contains("self-reported"));
        assert!(html.contains("not measured accuracy"));
        for removed in [
            ">Agree<",
            ">Labeled<",
            ">Accuracy<",
            ">Outcomes<",
            ">Outcome<",
            "Baseline",
            "baseline_only",
            "Labeled decisions",
            "Jev accuracy",
        ] {
            assert!(
                !html.contains(removed),
                "unexpected Workbench comparison: {removed}"
            );
        }
        let graph = |html: &str| {
            html.split("<svg class=\"chart\"")
                .nth(1)
                .unwrap()
                .split("</svg>")
                .next()
                .unwrap()
                .to_owned()
        };
        assert_eq!(
            graph(&html),
            graph(&render_workbench(&[row, outcome("a", "incorrect", 2)]))
        );
    }

    #[test]
    fn workbench_shows_an_empty_chart_state_without_confidence() {
        let mut row = checkpoint("a", "evidence_assessment", "run", "run", 1);
        row["payload"]
            .as_object_mut()
            .unwrap()
            .remove("recommendation_confidence");
        let html = render_workbench(&[row]);
        assert!(html.contains("No confidence samples yet"));
        assert!(!html.contains("<svg class=\"chart\""));
    }

    #[test]
    fn workbench_shows_token_and_cost_coverage_and_preserves_zero() {
        let html = render_workbench(&[
            json!({"event_type":"jev.checkpoint","payload":{"jev_input_tokens":120,"jev_output_tokens":3,"jev_cost_usd":0.00000504,"jev_cost_source":"list_price_estimate"}}),
            json!({"event_type":"jev.route","payload":{"jev_total_tokens":0,"jev_cost_usd":0,"jev_cost_source":"provider"}}),
            json!({"event_type":"jev.route","payload":{}}),
        ]);
        assert!(html.contains("Jev tokens</span><strong>123</strong>"));
        assert!(html.contains("$0.00000504"));
        assert!(html.contains("2 / 3 calls measured"));
        assert!(html.contains("1 provider-reported calls; 1 list-price estimates"));
        assert!(html.contains("Input tokens"));
        assert!(html.contains("Output tokens"));
        let empty = render_workbench(&[]);
        assert!(empty.contains("Jev tokens</span><strong>Unknown</strong>"));
        assert!(empty.contains("Jev cost · USD</span><strong>Unknown</strong>"));
    }

    #[test]
    fn workbench_renders_interaction_categories_and_context_versions() {
        let html = render_workbench(&[
            json!({"event_type":"jev.checkpoint","payload":{"family":"tool_selection","interaction_origin":"automatic_tool","context_version":"tool-context-1","recommendation_confidence":0.8}}),
            json!({"event_type":"jev.route","payload":{"interaction_origin":"session_routing","context_version":"task-metadata-1","recommendation_confidence":0.9}}),
            json!({"event_type":"jev.checkpoint","payload":{"family":"old"}}),
        ]);
        for label in [
            "Automatic tool check",
            "tool-context-1",
            "Session routing",
            "task-metadata-1",
            "Legacy",
            "Mean confidence",
        ] {
            assert!(html.contains(label), "missing category {label}");
        }
        assert!(!html.contains(">Accuracy<"));
    }

    #[test]
    fn confidence_chart_breaks_the_line_on_days_without_samples() {
        let day = |day, samples, value| grouped::DailyConfidence {
            day,
            samples,
            mean: value,
        };
        let chart = confidence_chart(&[day(100, 4, 0.5), day(101, 2, 1.0), day(110, 3, 0.0)]);
        // 0% sits on the plot floor (y=188), 50% midway, 100% on the top line.
        assert_eq!(chart["path"], "M48.0,102.0L109.6,16.0M664.0,188.0");
        assert_eq!(chart["points"][0]["percent"], "50.0");
        assert_eq!(chart["latest"]["date"], "1970-04-21");
        assert_eq!(
            chart["days"][0]["date"], "1970-04-21",
            "table lists newest first"
        );
        let ticks: Vec<&str> = chart["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["label"].as_str().unwrap())
            .collect();
        assert_eq!(
            ticks,
            ["04-11", "04-13", "04-15", "04-17", "04-19", "04-21"]
        );
        let nine_days = confidence_chart(&[day(0, 1, 1.0), day(8, 1, 1.0)]);
        assert_eq!(
            nine_days["ticks"].as_array().unwrap().len(),
            9,
            "short spans tick every day"
        );
        let single = confidence_chart(&[day(5, 3, 1.0 / 3.0)]);
        assert_eq!(single["path"], "M356.0,130.7");
        assert_eq!(single["ticks"].as_array().unwrap().len(), 1);
        assert_eq!(confidence_chart(&[])["points"], json!([]));
    }

    fn render_workbench(rows: &[Value]) -> String {
        let registry = UiRegistry::build(Some(&host()), &[contribution()])
            .unwrap()
            .unwrap();
        let checkpoints = grouped::checkpoint_groups(rows, false);
        let mut context = Context::new();
        context.insert("totals", &totals(rows.len(), &checkpoints));
        context.insert(
            "confidence_chart",
            &confidence_chart(&grouped::daily_checkpoint_confidence(rows, false)),
        );
        context.insert("checkpoints", &checkpoints);
        context.insert("routes", &grouped::route_groups(rows, false));
        context.insert("usage_labels", &json!({"input_tokens":"Input tokens", "output_tokens":"Output tokens", "tokens":"Total tokens", "cost_usd":"Cost · USD"}));
        context.insert(
            "usage",
            &grouped::usage_totals(&[&checkpoints, &grouped::route_groups(rows, false)]),
        );
        context.insert("recent", &rows.iter().map(event_row).collect::<Vec<_>>());
        context.insert("include_fixtures", &false);
        context.insert(
            "collection_settings",
            &crate::settings::CollectionSettings::default(),
        );
        context.insert("hook_settings", &crate::settings::HookSettings::default());
        context.insert("workflow_sessions", &0);
        decorate(&mut context, "Audit workbench");
        // Keys that `UiRegistry::render` injects at request time.
        for key in ["app_name", "environment", "csrf_token", "request_path"] {
            context.insert(key, "x");
        }
        context.insert("breadcrumbs", &Vec::<Breadcrumb>::new());
        context.insert("admin_navigation", &Vec::<Value>::new());
        context.insert("admin_actions", &Vec::<Value>::new());
        registry_tera(&registry)
            .render("audit/workbench.html", &context)
            .expect("renders")
    }

    fn directory_fixture(id: &str, date: &str, agent: &str, prompt: bool) -> Value {
        json!({"session_id":id,"label":format!("Repair {id}"),"agent":agent,"model":"model-v1","cwd":"/Projects/Working Tree","status":"running","first_at":format!("{date}T01:00:00Z"),"last_at":format!("{date}T02:00:00Z"),"tasks":{"t":{"name":"Repair parser","description":"Curated summary","status":"completed","outcome":"Regression passed","phase":"build"}},"prompts":if prompt{vec![json!({"text":"Fix Unicode imports"})]}else{vec![]},"initial_goal":"","events":[],"project":"Working Tree","worktree":false,"empty":false,"verdict":{"outcome":{"status":"completed","text":"Regression passed"},"checks":{},"todos_done":0,"todos_total":0,"attention":[],"unfinished":false,"verified":false,"duration":"1h 0m"}})
    }

    #[test]
    fn directory_filters_search_across_metadata_tasks_outcomes_and_prompts() {
        let data = vec![
            directory_fixture("a", "2026-10-02", "Codex", true),
            directory_fixture("b", "2026-10-01", "Claude Code", false),
        ];
        let query = WorkflowQuery {
            q: Some("unicode regression".into()),
            agent: Some("Codex".into()),
            model: Some("model-v1".into()),
            path: Some("WORKING tree".into()),
            status: Some("running".into()),
            phase: Some("build".into()),
            prompts: Some("recorded".into()),
            since: Some("2026-10-02".into()),
            until: Some("2026-10-02".into()),
            ..Default::default()
        };
        let directory = session_directory(&data, &query);
        assert_eq!(directory["total"], 1);
        assert_eq!(directory["rows"][0]["session_id"], "a");
        assert_eq!(directory["rows"][0]["completed_tasks"], 1);
        assert_eq!(directory["facets"]["agent"].as_array().unwrap().len(), 2);
        let none = session_directory(
            &data,
            &WorkflowQuery {
                q: Some("missing term".into()),
                ..Default::default()
            },
        );
        assert_eq!(none["total"], 0);
        let without = session_directory(
            &data,
            &WorkflowQuery {
                prompts: Some("none".into()),
                ..Default::default()
            },
        );
        assert_eq!(without["rows"][0]["session_id"], "b");
    }

    #[test]
    fn prepared_directory_preserves_full_session_filters_and_rendering() {
        use diesel::connection::SimpleConnection;
        use diesel::prelude::*;
        use diesel::sql_types::{BigInt, Text};
        let path =
            std::env::temp_dir().join(format!("audit-directory-{}.sqlite", uuid::Uuid::new_v4()));
        let url = path.to_str().unwrap();
        let mut connection = SqliteConnection::establish(url).unwrap();
        connection.batch_execute("CREATE TABLE events (id INTEGER PRIMARY KEY, aggregate_type TEXT NOT NULL DEFAULT 'AuditEvent', aggregate_id TEXT NOT NULL, event_type TEXT NOT NULL, payload TEXT NOT NULL, sequence BIGINT NOT NULL, timestamp_utc_us BIGINT NOT NULL)").unwrap();
        let mut rows = vec![];
        for (index, (kind, extra)) in [
            ("session_started", json!({"agent":"Codex","cwd":"/Code/Working Tree"})),
            ("prompt_recorded", json!({"prompt_id":"p","text":"Fix Unicode imports","part_index":0,"part_count":1})),
            ("task_started", json!({"name":"Repair parser","description":"Curated summary"})),
            ("phase_changed", json!({"phase":"build","phase_status":"active"})),
            ("tool_completed", json!({"tool_name":"cargo","options":["special-option"],"description":"integration check"})),
            ("task_completed", json!({"outcome":"Regression passed"})),
        ].into_iter().enumerate() {
            let mut payload = json!({"session_id":"session","task_id":"task","occurred_at":"2026-10-02T12:00:00Z"});
            payload.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let kind = format!("workflow.{kind}");
            let id = format!("event-{index}");
            diesel::sql_query("INSERT INTO events (id,aggregate_id,event_type,payload,sequence,timestamp_utc_us) VALUES (?,?,'AuditEventRecorded',?,1,?)")
                .bind::<BigInt,_>(index as i64 + 1).bind::<Text,_>(&id)
                .bind::<Text,_>(json!({"event_type":kind,"payload":payload}).to_string())
                .bind::<BigInt,_>(index as i64 + 1).execute(&mut connection).unwrap();
            rows.push(json!({"id":id,"event_type":kind,"payload":payload,"version":1,"recorded_at_us":index as i64+1}));
        }
        let store = ReportStore::open(url).unwrap();
        store.refresh().unwrap();
        let full = crate::workflow::sessions(&rows);
        let compact = store.sessions().unwrap();
        assert!(compact[0].get("events").is_none());
        for query in [
            WorkflowQuery::default(),
            WorkflowQuery {
                phase: Some("build".into()),
                prompts: Some("recorded".into()),
                q: Some("unicode regression".into()),
                ..Default::default()
            },
            WorkflowQuery {
                q: Some("special-option".into()),
                ..Default::default()
            },
            WorkflowQuery {
                prompts: Some("none".into()),
                ..Default::default()
            },
        ] {
            // Search history is now queried from disk instead of duplicated in
            // each directory document; compare the actual production reader.
            let actual = stored_directory(&store, &query).unwrap();
            let expected = session_directory(&full, &query);
            assert_eq!(
                render_directory_value(&actual),
                render_directory_value(&expected)
            );
        }
        let mut connection = store.connection().unwrap();
        // Multiple pages, ties, Unicode sorting, empty rows and every sort retain the
        // pure reducer's results, including global facets and pulse counts.
        for index in 0..35 {
            let mut row = compact[0].clone();
            row["session_id"] = json!(format!("extra-{index:02}"));
            row["label"] = json!(if index % 2 == 0 { "Éclair" } else { "alpha" });
            row["agent"] = json!(if index % 2 == 0 { "Codex" } else { "Claude" });
            row["empty"] = json!(index % 7 == 0);
            row["last_at"] = json!(format!("2026-10-{:02}T12:00:00Z", index % 28 + 1));
            diesel::sql_query("INSERT INTO dashboard_reports(key,document) VALUES(?,?)")
                .bind::<Text, _>(format!("directory:extra-{index:02}"))
                .bind::<Text, _>(row.to_string())
                .execute(&mut connection)
                .unwrap();
        }
        let all = store.sessions().unwrap();
        for sort in [
            "latest",
            "oldest",
            "name",
            "name_desc",
            "project",
            "project_desc",
            "progress",
            "progress_desc",
            "checks",
            "checks_desc",
            "tasks",
            "prompts",
            "unexpected",
        ] {
            let query = WorkflowQuery {
                sort: Some(sort.into()),
                page: Some(2),
                per_page: Some(5),
                ..Default::default()
            };
            assert_eq!(
                stored_directory(&store, &query).unwrap(),
                session_directory(&all, &query),
                "sort={sort}"
            );
        }
        for query in [
            WorkflowQuery {
                agent: Some("Claude".into()),
                empty: Some("show".into()),
                page: Some(3),
                per_page: Some(3),
                ..Default::default()
            },
            WorkflowQuery {
                q: Some("unicode regression".into()),
                since: Some("2026-10-10".into()),
                until: Some("2026-10-20".into()),
                timezone: Some("America/Chicago".into()),
                ..Default::default()
            },
            WorkflowQuery {
                since: Some("2026-02-30".into()),
                ..Default::default()
            },
        ] {
            assert_eq!(
                stored_directory(&store, &query).unwrap(),
                session_directory(&all, &query)
            );
        }
        drop(connection);
        std::fs::remove_file(&path).unwrap();
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}.dashboard.sqlite{suffix}", path.display()));
        }
    }

    #[test]
    fn directory_refresh_moves_new_interaction_first_and_keeps_applied_filters() {
        use diesel::connection::SimpleConnection;
        use diesel::prelude::*;
        use diesel::sql_types::{BigInt, Text};
        let path =
            std::env::temp_dir().join(format!("audit-recency-{}.sqlite", uuid::Uuid::new_v4()));
        let mut connection = SqliteConnection::establish(path.to_str().unwrap()).unwrap();
        connection.batch_execute("CREATE TABLE events (id INTEGER PRIMARY KEY, aggregate_type TEXT NOT NULL DEFAULT 'AuditEvent', aggregate_id TEXT NOT NULL, event_type TEXT NOT NULL, payload TEXT NOT NULL, sequence BIGINT NOT NULL, timestamp_utc_us BIGINT NOT NULL)").unwrap();
        let store = ReportStore::open(path.to_str().unwrap()).unwrap();
        let query = WorkflowQuery {
            agent: Some("Codex".into()),
            sort: Some("latest".into()),
            per_page: Some(1),
            page: Some(1),
            ..Default::default()
        };
        for (index, (id, day, agent)) in [
            ("older", "01", "Codex"),
            ("newer", "02", "Codex"),
            ("excluded", "03", "Other"),
            ("older", "04", "Codex"),
        ]
        .into_iter()
        .enumerate()
        {
            let payload = json!({"event_type":"workflow.prompt_recorded", "payload":{"session_id":id,"agent":agent,"prompt_id":format!("p-{index}"),"text":"Repair session","occurred_at":format!("2026-11-{day}T12:00:00Z")}});
            diesel::sql_query("INSERT INTO events (id,aggregate_id,event_type,payload,sequence,timestamp_utc_us) VALUES (?,?,'AuditEventRecorded',?,1,?)")
                .bind::<BigInt,_>(index as i64+1).bind::<Text,_>(format!("event-{index}"))
                .bind::<Text,_>(payload.to_string()).bind::<BigInt,_>(index as i64+1).execute(&mut connection).unwrap();
            store.refresh().unwrap();
            if index >= 1 {
                let directory = stored_directory(&store, &query).unwrap();
                assert_eq!(
                    directory["rows"][0]["session_id"],
                    if index == 3 { "older" } else { "newer" }
                );
                assert_eq!(directory["total"], 2);
                assert_eq!(directory["page"], 1);
                assert!(directory["next"].as_str().unwrap().contains("agent=Codex"));
                assert!(directory["next"].as_str().unwrap().contains("sort=latest"));
            }
        }
        drop(store);
        drop(connection);
        for suffix in [
            "",
            "-wal",
            "-shm",
            ".dashboard.sqlite",
            ".dashboard.sqlite-wal",
            ".dashboard.sqlite-shm",
        ] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn directory_pagination_sorting_dates_and_urls_are_bounded() {
        let data = vec![
            directory_fixture("a", "2026-10-02", "Codex", true),
            directory_fixture("b", "2026-10-01", "Claude Code", false),
        ];
        let page = session_directory(
            &data,
            &WorkflowQuery {
                sort: Some("oldest".into()),
                per_page: Some(1),
                page: Some(usize::MAX),
                ..Default::default()
            },
        );
        assert_eq!(page["page"], 2);
        assert_eq!(page["rows"][0]["session_id"], "a");
        assert!(page["previous"].as_str().unwrap().contains("sort=oldest"));
        assert!(page["next"].as_str().unwrap().is_empty());
        let bad = session_directory(
            &data,
            &WorkflowQuery {
                since: Some("2026-02-30".into()),
                ..Default::default()
            },
        );
        assert_eq!(bad["total"], 0);
        assert!(!bad["errors"].as_array().unwrap().is_empty());
        assert!(valid_date("2024-02-29"));
        assert!(!valid_date("2026-02-29"));
        assert!(!valid_date("9999-99-99"));
        let url = directory_url(
            &WorkflowQuery {
                q: Some("work & café".into()),
                path: Some("/Working Tree".into()),
                ..Default::default()
            },
            2,
        );
        assert!(url.contains("q=work%20%26%20caf%C3%A9"));
        assert!(url.contains("path=%2FWorking%20Tree"));
    }

    fn render_directory(sessions: &[Value], query: &WorkflowQuery) -> String {
        render_directory_value(&session_directory(sessions, query))
    }
    fn render_directory_value(directory: &Value) -> String {
        let mut context = Context::new();
        context.insert("directory", directory);
        decorate(&mut context, "Workflow sessions");
        for key in ["app_name", "environment", "csrf_token", "request_path"] {
            context.insert(key, "x");
        }
        context.insert("breadcrumbs", &Vec::<Breadcrumb>::new());
        context.insert("admin_navigation", &Vec::<Value>::new());
        context.insert("admin_actions", &Vec::<Value>::new());
        registry_tera(
            &UiRegistry::build(Some(&host()), &[contribution()])
                .unwrap()
                .unwrap(),
        )
        .render("audit/sessions.html", &context)
        .unwrap()
    }

    #[test]
    fn directory_triage_counts_quick_filters_day_headings_and_hides_empty_sessions() {
        // Anchor fixtures at noon so two hours ago always means today.
        let now = Utc::now()
            .date_naive()
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc();
        let at = |hours_ago: i64| {
            (now - chrono::Duration::hours(hours_ago))
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        };
        let ev = |session: &str, kind: &str, hours_ago: i64, extra: Value| {
            let mut payload = json!({"session_id": session, "task_id": format!("{session}-t"), "occurred_at": at(hours_ago)});
            payload
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            json!({"event_type": format!("workflow.{kind}"), "payload": payload})
        };
        let rows = vec![
            // Blocked and failing: needs attention.
            ev("blocked", "session_started", 1, json!({"cwd": "/Code/app"})),
            ev(
                "blocked",
                "session_updated",
                1,
                json!({"herdr_tab": "PR 9 review"}),
            ),
            ev("blocked", "task_started", 1, json!({"name": "review-pr-9"})),
            ev(
                "blocked",
                "review",
                1,
                json!({"check": "review", "exit_code": 1}),
            ),
            ev(
                "blocked",
                "task_blocked",
                1,
                json!({"outcome": "Cleanup failed"}),
            ),
            // Verified and completed today.
            ev("done", "task_started", 2, json!({"name": "Ship docs"})),
            ev(
                "done",
                "verification",
                2,
                json!({"check": "verify", "exit_code": 0}),
            ),
            ev(
                "done",
                "review",
                2,
                json!({"check": "review", "exit_code": 0}),
            ),
            ev("done", "task_completed", 2, json!({"outcome": "Docs live"})),
            // Ended with open todos: unfinished, several days ago.
            ev("open", "session_started", 80, json!({})),
            ev("open", "task_started", 80, json!({"name": "Half done"})),
            ev(
                "open",
                "todo_updated",
                80,
                json!({"todo_id": "a", "description": "a", "status": "pending"}),
            ),
            ev("open", "session_ended", 80, json!({})),
            // A probe with nothing to review.
            ev(
                "probe",
                "session_started",
                3,
                json!({"cwd": "/Library/Probe"}),
            ),
        ];
        let sessions = crate::workflow::sessions(&rows);
        let directory = session_directory(&sessions, &WorkflowQuery::default());
        assert_eq!(directory["total"], 3);
        assert_eq!(directory["hidden_empty"], 1);
        assert_eq!(
            directory["pulse"],
            json!({"running": 1, "needs": 1, "unfinished": 1, "verified_today": 1})
        );
        let headings: Vec<&str> = directory["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["day_heading"].as_str())
            .collect();
        assert_eq!(headings.len(), 2, "two calendar days: {headings:?}");
        assert!(headings[0].starts_with("Today · ") || headings[0].starts_with("Yesterday · "));
        // Quick filters.
        let only = |attention: &str| {
            let d = session_directory(
                &sessions,
                &WorkflowQuery {
                    attention: Some(attention.into()),
                    ..Default::default()
                },
            );
            d["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["session_id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(only("needs"), ["blocked"]);
        let needs = render_directory(
            &sessions,
            &WorkflowQuery {
                attention: Some("needs".into()),
                ..Default::default()
            },
        );
        assert!(needs
            .contains(r#"<span class="badge badge--tab" title="Herdr tab">PR 9 review</span>"#));
        let by_tab = session_directory(
            &sessions,
            &WorkflowQuery {
                q: Some("PR 9 review".into()),
                ..Default::default()
            },
        );
        assert_eq!(by_tab["total"], 1);
        assert_eq!(only("unfinished"), ["open"]);
        assert_eq!(only("verified"), ["done"]);
        let shown = session_directory(
            &sessions,
            &WorkflowQuery {
                empty: Some("show".into()),
                ..Default::default()
            },
        );
        assert_eq!(
            (shown["total"].as_u64(), shown["hidden_empty"].as_u64()),
            (Some(4), Some(0))
        );
        // Other sorts do not split rows by day.
        let by_name = session_directory(
            &sessions,
            &WorkflowQuery {
                sort: Some("name".into()),
                ..Default::default()
            },
        );
        assert!(by_name["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["day_heading"].is_null()));
        // Sorting from a column title does not open More filters.
        assert_eq!(by_name["advanced"], false);
        let order = |sort: &str| {
            session_directory(
                &sessions,
                &WorkflowQuery {
                    sort: Some(sort.into()),
                    ..Default::default()
                },
            )["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["session_id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(order("checks"), ["blocked", "open", "done"]);
        assert_eq!(order("checks_desc"), ["done", "open", "blocked"]);
        assert_eq!(order("latest"), ["blocked", "done", "open"]);
        assert_eq!(order("oldest"), ["open", "done", "blocked"]);
        let reversed = order("name_desc");
        let mut forward = order("name");
        forward.reverse();
        assert_eq!(reversed, forward);
        assert_eq!(
            order("progress_desc").last().map(String::as_str),
            Some("done")
        );
        // Titles link to their first sort; the active title reverses it.
        let columns = |sort: Option<&str>| {
            session_directory(
                &sessions,
                &WorkflowQuery {
                    sort: sort.map(Into::into),
                    ..Default::default()
                },
            )["columns"]
                .clone()
        };
        let default = columns(None);
        assert_eq!(default[0]["label"], "Session");
        assert!(default[0]["href"].as_str().unwrap().contains("sort=name&"));
        assert_eq!(default[4]["active"], true);
        assert_eq!(default[4]["direction"], "descending");
        assert!(default[4]["href"].as_str().unwrap().contains("sort=oldest"));
        let by_project = columns(Some("project"));
        assert_eq!(by_project[1]["direction"], "ascending");
        assert!(by_project[1]["href"]
            .as_str()
            .unwrap()
            .contains("sort=project_desc"));
        assert_eq!(by_project[4]["active"], false);
        let html = render_directory(
            &sessions,
            &WorkflowQuery {
                sort: Some("project_desc".into()),
                attention: Some("needs".into()),
                ..Default::default()
            },
        );
        assert!(html.contains(r#"aria-sort="descending""#));
        // Sort links keep the active filters.
        assert!(html.contains("sort=project&amp;attention=needs"));

        let html = render_directory(&sessions, &WorkflowQuery::default());
        assert!(html.contains("Needs attention"));
        assert!(html.contains("Review PR 9"));
        assert!(html.contains("task blocked, check failed"));
        assert!(html.contains("Completed:</span> Docs live"));
        assert!(html.contains("1 empty session hidden"));
        assert!(html.contains("empty=show"));
        assert!(html.contains("class=\"badge badge--error\">review<"));
        assert!(html.contains("0/1 todos"));
        assert!(html.contains("data-client-relative="));
        assert!(
            !html.contains("<details class=\"more-filters\" open"),
            "advanced filters start closed"
        );
        let filtered = render_directory(
            &sessions,
            &WorkflowQuery {
                attention: Some("needs".into()),
                ..Default::default()
            },
        );
        assert!(filtered.contains("class=\"chip is-active\""));
        assert!(
            filtered.contains("name=\"attention\" value=\"needs\""),
            "search keeps the quick filter"
        );
        assert!(day_heading(
            "2025-12-31",
            chrono::NaiveDate::from_ymd_opt(2026, 1, 9).unwrap()
        )
        .ends_with("Dec 31, 2025"));
        assert_eq!(
            day_heading("", chrono::NaiveDate::from_ymd_opt(2026, 1, 9).unwrap()),
            "Date unknown"
        );
    }

    #[test]
    fn session_directory_template_renders_rows_filters_and_empty_results() {
        let mut data = vec![directory_fixture("id-hash", "2026-10-02", "Codex", true)];
        data[0]["label"] = json!("Repair <script>alert</script>");
        for query in [
            WorkflowQuery::default(),
            WorkflowQuery {
                q: Some("no-match".into()),
                ..Default::default()
            },
        ] {
            let mut context = Context::new();
            context.insert("directory", &session_directory(&data, &query));
            decorate(&mut context, "Workflow sessions");
            for key in ["app_name", "environment", "csrf_token", "request_path"] {
                context.insert(key, "x");
            }
            context.insert("breadcrumbs", &Vec::<Breadcrumb>::new());
            context.insert("admin_navigation", &Vec::<Value>::new());
            context.insert("admin_actions", &Vec::<Value>::new());
            let registry = UiRegistry::build(Some(&host()), &[contribution()])
                .unwrap()
                .unwrap();
            let html = registry_tera(&registry)
                .render("audit/sessions.html", &context)
                .unwrap();
            assert!(html.contains("Apply filters"));
            assert!(!html.contains("session-selector"));
            assert!(!html.contains("<script>alert</script>"));
            if query.q.is_none() {
                assert!(html.contains("Repair &lt;script&gt;"));
                assert!(html.contains("return_to="));
                assert!(!html.contains(">id-hash<"));
            } else {
                assert!(html.contains("No matching sessions"));
            }
        }
    }

    #[test]
    fn workflow_renders_tasks_with_phase_history() {
        let rows = vec![
            json!({"id":"evidence-id","recorded_at_us":123,"event_type":"workflow.tool_completed","payload":{"session_id":"session","task_id":"task","tool_name":"Tool <script>bad</script>","tool_call_id":"call-id","duration_ms":42,"exit_code":0,"outcome":"succeeded","occurred_at":"2026-10-02T00:03:00Z"}}),
            json!({"event_type":"workflow.session_updated","payload":{"session_id":"session","agent":"Codex","model":"example-model","cwd":"/example/Working Tree","occurred_at":"2026-10-02T00:00:00Z"}}),
            json!({"event_type":"workflow.prompt_recorded","payload":{"session_id":"session","task_id":"task","prompt_id":"p","part_index":0,"part_count":1,"text":"Example goal <script>bad</script>","occurred_at":"2026-10-02T00:00:00Z"}}),
            json!({"event_type":"workflow.task_started","payload":{"session_id":"session","task_id":"task","name":"Example task","status":"running","occurred_at":"2026-10-02T00:00:00Z"}}),
            json!({"event_type":"workflow.phase_changed","payload":{"session_id":"session","task_id":"task","phase":"build","phase_status":"active","occurred_at":"2026-10-02T00:01:00Z"}}),
            json!({"event_type":"workflow.review","payload":{"session_id":"session","task_id":"task","check":"review","exit_code":0,"outcome":"passed","occurred_at":"2026-10-02T00:02:00Z"}}),
            json!({"event_type":"workflow.todo_created","payload":{"session_id":"session","task_id":"task","todo_id":"item-a","description":"Repair <script>bad</script>","criterion":"Navigation regression passes","reason":"Initial scope","revision":1,"status":"pending","occurred_at":"2026-10-02T00:00:00Z"}}),
            json!({"event_type":"workflow.plan_registered","payload":{"session_id":"session","task_id":"task","description":"Complete initial scope","revision":1,"occurred_at":"2026-10-02T00:00:00Z"}}),
            json!({"event_type":"workflow.todo_updated","payload":{"session_id":"session","task_id":"task","todo_id":"item-a","description":"Repair <script>bad</script>","criterion":"Navigation regression passes","reason":"Regression confirmed","revision":2,"status":"completed","previous_status":"pending","evidence":"Navigation regression succeeded","occurred_at":"2026-10-02T00:02:00Z"}}),
        ];
        let sessions = crate::workflow::sessions(&rows);
        // Opening the task from a link renders its details inline.
        let query = WorkflowQuery {
            session_id: Some("session".into()),
            task_id: Some("task".into()),
            ..WorkflowQuery::default()
        };
        for selected in &sessions {
            let html = render_session(selected, &query);
            assert!(html.contains("Navigation regression passes"));
            assert!(html.contains("Navigation regression succeeded"));
            assert!(html.contains("Revision history · 2"));
            assert!(html.contains("Plan history · 1"));
            assert!(html.contains("todo_id=item-a"));
            assert!(html.contains("Repair &lt;script&gt;"));
            assert!(!html.contains("<script>bad</script>"));
            assert!(html.contains("Example task"));
            assert!(html.contains("Back to sessions"));
            assert!(html.contains("Session metadata"));
            assert!(!html.contains("Session analysis"));
            assert!(html.contains("<dd>Codex</dd>"));
            assert!(html.contains("<dd>example-model</dd>"));
            assert!(html.contains("Working directory"));
            assert!(html.contains("build: active"));
            assert!(html.contains("1/1 todos"));
            assert!(html.contains("Started <time data-client-time=\"2026-10-02T00:00:00Z\">"));
            assert!(html.contains("Added <time data-client-time=\"2026-10-02T00:00:00Z\">"));
            assert!(html.contains("Updated <time data-client-time=\"2026-10-02T00:02:00Z\">"));
            // Verdict strip and the signal view.
            assert!(html.contains("Session verdict"));
            assert!(html.contains("review 1/1"));
            assert!(html.contains("no verify"));
            assert!(html.contains("1 / 1 done"));
            assert!(html.contains("Phase: build"));
            assert!(html.contains("review passed"));
            assert!(html.contains("Todo done: Repair &lt;script&gt;"));
            assert!(html.contains("Example goal &lt;script&gt;bad&lt;"));
            assert!(html.contains("1 tool call · Tool &lt;script&gt;"));
            assert!(!html.contains("Event evidence"));
            // Raw events keep every card with its evidence.
            let raw = render_session(
                selected,
                &WorkflowQuery {
                    view: Some("all".into()),
                    ..query.clone()
                },
            );
            assert!(raw.contains("Tool succeeded"));
            assert!(raw.contains("42 ms"));
            assert!(raw.contains("call-id"));
            assert!(raw.contains("evidence-id"));
            assert!(raw.contains("Tool &lt;script&gt;"));
            assert!(!raw.contains("<script>bad</script>"));
            assert!(raw.contains("review · exit 0"));
            assert!(raw.contains("Event evidence"));
        }
    }

    fn render_session(session: &Value, query: &WorkflowQuery) -> String {
        let registry = UiRegistry::build(Some(&host()), &[contribution()])
            .unwrap()
            .unwrap();
        let mut context = Context::new();
        decorate(&mut context, "Workflow audit");
        for key in ["app_name", "environment", "csrf_token", "request_path"] {
            context.insert(key, "x");
        }
        context.insert("breadcrumbs", &Vec::<Breadcrumb>::new());
        context.insert("admin_navigation", &Vec::<Value>::new());
        context.insert("admin_actions", &Vec::<Value>::new());
        context.insert("sessions", &true);
        context.insert("selected", session);
        session_view(session, query, &mut context);
        registry_tera(&registry)
            .render("audit/workflow.html", &context)
            .expect("Workflow session renders")
    }

    #[test]
    fn workflow_page_shows_turn_context_under_its_prompt_and_for_unstored_prompts() {
        let rows = vec![
            json!({"event_type":"workflow.task_started","payload":{"session_id":"s","task_id":"t","name":"Repair parser","status":"running","occurred_at":"2026-10-02T00:00:01Z"}}),
            json!({"event_type":"workflow.prompt_recorded","payload":{"session_id":"s","task_id":"t","prompt_id":"p1","part_index":0,"part_count":1,"text":"Fix it","occurred_at":"2026-10-02T00:00:02Z"}}),
        ];
        let mut session = crate::workflow::sessions(&rows).remove(0);
        let chunk = |entry: &str, index: u64, text: &str, kind: &str, truncated: bool| json!({"payload":{"session_id":"s","prompt_id":"p1","entry_id":entry,"entry_index":index,"role":"assistant","kind":kind,"part_index":0,"part_count":1,"text":text,"entry_bytes":text.len(),"truncated":truncated,"input_tokens":10,"output_tokens":4,"occurred_at":"2026-10-02T00:00:03Z"}});
        let turn = crate::workflow::context_turn(
            &[
                chunk("a", 0, "read the <file>", "tool_use", false),
                chunk("b", 1, "all done", "text", true),
            ],
            10,
        );
        let query = WorkflowQuery {
            session_id: Some("s".into()),
            ..WorkflowQuery::default()
        };
        let mut indexed = timeline_rows(&session, &query);
        for row in indexed.iter_mut().filter(|row| row["category"] == "prompt") {
            row["turn_context"] = turn.clone();
        }
        session["indexed_total"] = json!(indexed.len());
        session["indexed_rows"] = json!(indexed);
        let mut orphan =
            crate::workflow::context_turn(&[chunk("o", 0, "lone <i>reply</i>", "text", false)], 10);
        orphan["prompt_id"] = json!("p-unstored");
        session["orphan_context"] = json!([orphan]);
        let html = render_session(&session, &query);
        assert!(html.contains("Turn context · 2 entries · 20 input · 8 output tokens"));
        assert!(html.find("read the &lt;file&gt;").unwrap() < html.find("all done").unwrap());
        assert!(html.contains("tool_use") && html.contains("truncated") && html.contains("bytes"));
        assert!(!html.contains("<file>"));
        assert!(html.contains("Turn context without a stored prompt"));
        assert!(html.contains("lone &lt;i&gt;reply&lt;&#x2F;i&gt;"));
        assert!(html.contains("p-unstored"));
        session["orphan_context"] = json!([]);
        assert!(!render_session(&session, &query).contains("without a stored prompt"));
    }

    #[test]
    fn turn_context_json_renders_escaped_folds_and_leaves_prose_a_paragraph() {
        let chunk = |entry: &str, index: u64, text: &str| json!({"payload":{"entry_id":entry,"entry_index":index,"role":"assistant","kind":"tool_use","part_index":0,"part_count":1,"text":text,"entry_bytes":text.len(),"truncated":false}});
        let mut turn = crate::workflow::context_turn(
            &[
                chunk(
                    "a",
                    0,
                    r#"Bash {"command":"echo <b>","<b>k":[{"x":"<i>"}]}"#,
                ),
                chunk("c", 1, "plain <u>prose</u>"),
                chunk("d", 2, "out <em>\n{\"k\":\"<s>"),
            ],
            10,
        );
        let render = |turn: &Value| {
            let mut context = Context::new();
            context.insert("ctx", turn);
            fragments()
                .render("audit/partials/turn-context.html", &context)
                .expect("Turn context renders")
        };
        // Without the page's fold tokens the indented text is still shown whole.
        assert!(render(&turn).contains(
            "<pre class=\"prompt-text turn-entry__json\">out &lt;em&gt;\n{\n  &quot;k&quot;: &quot;&lt;s&gt;</pre>"
        ));
        crate::workflow::context_display(&mut turn);
        let html = render(&turn);
        assert!(html.contains(concat!(
            "<div class=\"prompt-text turn-entry__json\">",
            "<details open><summary>Bash {<span class=\"turn-entry__hint\"> … 2 keys }</span></summary>",
            "<details open><summary>  &quot;&lt;b&gt;k&quot;: [<span class=\"turn-entry__hint\"> … 1 item ],</span></summary>",
            "<details><summary>    {<span class=\"turn-entry__hint\"> … 1 key }</span></summary>",
            "<div>      &quot;x&quot;: &quot;&lt;i&gt;&quot;</div><div>    }</div></details>",
            "<div>  ],</div></details>",
            "<div>  &quot;command&quot;: &quot;echo &lt;b&gt;&quot;</div><div>}</div></details></div>",
        )));
        assert!(html.contains(concat!(
            "<div class=\"prompt-text turn-entry__json\"><div>out &lt;em&gt;</div>",
            "<details open><summary>{<span class=\"turn-entry__hint\"> … 1 key</span></summary>",
            "<div>  &quot;k&quot;: &quot;&lt;s&gt;</div></details></div>",
        )));
        assert!(html.contains("<p class=\"prompt-text\">plain &lt;u&gt;prose&lt;&#x2F;u&gt;</p>"));
        assert_eq!(html.matches("<details").count(), 5);
        assert_eq!(html.matches("</details>").count(), 5);
        assert!(!html.contains("<pre"));
        for tag in ["<b>", "<i>", "<u>", "<em>", "<s>"] {
            assert!(!html.contains(tag), "{tag}");
        }
    }

    #[test]
    fn flow_view_draws_one_lane_per_prompt_with_icons_and_inspectable_blocks() {
        let at = |second: usize| format!("2026-10-02T00:00:{second:02}Z");
        let rows = vec![
            json!({"event_type":"workflow.task_started","payload":{"session_id":"s","task_id":"t","name":"Repair parser","status":"running","occurred_at":at(1)}}),
            json!({"event_type":"workflow.prompt_recorded","payload":{"session_id":"s","task_id":"t","prompt_id":"p1","part_index":0,"part_count":1,"text":"Fix the <b>parser</b>","occurred_at":at(2)}}),
            json!({"event_type":"workflow.tool_completed","payload":{"session_id":"s","task_id":"t","tool_name":"mcp__browser__navigate","tool_label":"Open <the> page","outcome":"succeeded","exit_code":0,"duration_ms":12,"occurred_at":at(3)}}),
            json!({"event_type":"workflow.tool_failed","payload":{"session_id":"s","task_id":"t","tool_name":"Bash","tool_label":"Run the test suite","tool_command":"make <test>","outcome":"failed","exit_code":2,"occurred_at":at(4)}}),
            json!({"event_type":"workflow.decision","payload":{"session_id":"s","task_id":"t","description":"Pick the fix","options":["patch","rewrite"],"selected":"patch","occurred_at":at(5)}}),
            json!({"event_type":"workflow.prompt_recorded","payload":{"session_id":"s","task_id":"t","prompt_id":"p2","part_index":0,"part_count":1,"text":"Now verify","occurred_at":at(6)}}),
            json!({"event_type":"workflow.verification","payload":{"session_id":"s","task_id":"t","check":"verify","exit_code":0,"ran":3,"occurred_at":at(7)}}),
        ];
        let session = crate::workflow::sessions(&rows).remove(0);
        let mut query = WorkflowQuery {
            session_id: Some("s".into()),
            view: Some("flow".into()),
            ..WorkflowQuery::default()
        };
        // Newest first: the latest prompt's lane leads; blocks read left to right.
        let flow = flow_lanes(&session, &query);
        let lanes = flow["lanes"].as_array().unwrap();
        assert_eq!(lanes.len(), 3);
        assert_eq!(lanes[0]["prompt"]["prompt_number"], 2);
        assert_eq!(lanes[2]["prompt"], Value::Null);
        let icons = |lane: &Value| -> Vec<String> {
            lane["blocks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| b["icon"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(icons(&lanes[0]), ["prompt", "check-ok"]);
        assert_eq!(
            icons(&lanes[1]),
            ["prompt", "tools", "tool-fail", "decision"]
        );
        assert_eq!(icons(&lanes[2]), ["task"]);
        let burst = &lanes[1]["blocks"][1];
        assert_eq!(burst["tools"][0]["short"], "navigate");
        assert_eq!(burst["call_list"][0]["short"], "navigate");
        // Inspector fields drop shared identifiers and empty values.
        let fields = lanes[1]["blocks"][2]["fields"].as_array().unwrap();
        assert!(fields
            .iter()
            .any(|f| f["key"] == "tool label" && f["value"] == "Run the test suite"));
        assert!(fields
            .iter()
            .all(|f| f["key"] != "session id" && f["key"] != "schema version"));
        query.order = Some("oldest".into());
        assert_eq!(
            flow_lanes(&session, &query)["lanes"][0]["prompt"],
            Value::Null
        );
        query.order = None;

        let html = render_session(&session, &query);
        assert!(html.contains("class=\"flow-inspector\""));
        assert_eq!(count(&html, "class=\"flow-lane\""), 3);
        assert_eq!(count(&html, "data-flow-open=\"flow-"), 7);
        for icon in [
            "prompt",
            "tools",
            "tool-fail",
            "decision",
            "check-ok",
            "task",
        ] {
            assert!(
                html.contains(&format!("<use href=\"#fi-{icon}\"/>")),
                "{icon} icon"
            );
            assert!(
                html.contains(&format!("<symbol id=\"fi-{icon}\"")),
                "{icon} symbol"
            );
        }
        assert!(html.contains("<template id=\"flow-2\">"));
        assert!(html.contains("Run the test suite"));
        assert!(html.contains("make &lt;test&gt;"));
        assert!(!html.contains("make <test>"));
        assert!(html.contains("Open &lt;the&gt; page"));
        assert!(html.contains("Fix the &lt;b&gt;parser"));
        assert!(!html.contains("<b>parser</b>"));
        assert!(html.contains("name=\"view\" value=\"flow\""));
        assert!(html.contains("data-flow=\"true\""));
        assert!(html.contains("aria-current=\"true\">Flow"));
        // The diagram is drawn whole, so it has no show-more control.
        assert!(!html.contains("data-more=\"timeline\""));
        // The signal list names the failed command under its headline.
        query.view = None;
        let signal = render_session(&session, &query);
        assert!(signal.contains(
            "Bash failed (exit 2)</span><span class=\"signal-detail\">make &lt;test&gt;"
        ));
        assert!(!signal.contains("class=\"flow-inspector\""));
    }

    fn busy_session() -> Value {
        let at = |minute: usize| format!("2026-10-02T00:{minute:02}:00Z");
        let mut rows = Vec::new();
        for n in 1..=5 {
            rows.push(json!({"event_type":"workflow.prompt_recorded","payload":{"session_id":"s","task_id":"t1","prompt_id":format!("p{n}"),"part_index":0,"part_count":1,"text":format!("Prompt number {n}"),"occurred_at":at(n)}}));
        }
        for n in 1..=4 {
            rows.push(json!({"event_type":"workflow.task_started","payload":{"session_id":"s","task_id":format!("t{n}"),"name":format!("Task {n}"),"status":"running","occurred_at":at(10 + n)}}));
            rows.push(json!({"event_type":"workflow.todo_created","payload":{"session_id":"s","task_id":format!("t{n}"),"todo_id":format!("d{n}"),"description":format!("Todo of task {n}"),"criterion":"Done","reason":"Plan","revision":1,"status":"pending","occurred_at":at(10 + n)}}));
        }
        for n in 0..16 {
            rows.push(json!({"event_type":"workflow.tool_completed","payload":{"session_id":"s","task_id":"t2","tool_name":"Bash","outcome":"succeeded","exit_code":0,"occurred_at":at(20 + n)}}));
        }
        crate::workflow::sessions(&rows).remove(0)
    }

    fn count(html: &str, needle: &str) -> usize {
        html.matches(needle).count()
    }

    #[test]
    fn session_lists_open_with_two_rows_and_a_show_more_control() {
        let session = busy_session();
        let mut query = WorkflowQuery {
            session_id: Some("s".into()),
            ..WorkflowQuery::default()
        };
        let html = render_session(&session, &query);
        assert_eq!(count(&html, "class=\"row-item task-row"), 2);
        assert!(html.contains("Showing 2 of 4 tasks"));
        // Signal view: 5 prompt chapters, 4 task starts and one burst for the 16 tool
        // calls; todo creation is bookkeeping and stays out.
        assert_eq!(count(&html, "class=\"signal-chapter\""), 5);
        assert!(html.contains("16 tool calls · Bash 16"));
        assert!(html.contains("Task started: Task 3"));
        let timeline =
            &html[html.find("id=\"timeline\"").unwrap()..html.find("session-aside").unwrap()];
        assert!(!timeline.contains("Todo of task 1"));
        assert!(html.contains("Showing 10 of 10 entries"));
        // Newest first by default: the latest prompt's chapter leads, and the
        // order toggle restores source order without losing the view.
        assert!(timeline.find(">P5<").unwrap() < timeline.find(">P1<").unwrap());
        assert!(html.contains("Signal view, newest first"));
        let decoded = html.replace("&#x2F;", "/").replace("&amp;", "&");
        assert!(decoded.contains(
            "href=\"/workflow?session_id=s&order=oldest&return_to=%2Fworkflow#timeline\""
        ));
        let oldest = render_session(
            &session,
            &WorkflowQuery {
                order: Some("oldest".into()),
                ..query.clone()
            },
        );
        assert!(oldest.find(">P1<").unwrap() < oldest.find(">P5<").unwrap());
        assert!(
            oldest.contains("name=\"order\" value=\"oldest\""),
            "filters keep the order"
        );
        assert!(oldest.contains("⇅ Newest first"));
        // Prompts open their chapter instead of a separate list.
        assert!(!html.contains("class=\"row-item prompt-row\""));
        assert!(html.contains("Prompt number 4"));
        // Raw events keep the full list, ten at a time.
        query.view = Some("all".into());
        let html = render_session(&session, &query);
        assert_eq!(count(&html, "<li data-category="), 10);
        assert!(html.contains("Showing 10 of 29 events"));
        // Raw events also lead with the latest: the last tool return is at the top.
        let raw = &html[html.find("id=\"timeline-list\"").unwrap()..];
        assert!(
            raw.find("2026-10-02T00:35:00Z").unwrap() < raw.find("2026-10-02T00:34:00Z").unwrap()
        );
        // Attribute values are escaped (`/` as `&#x2F;`); compare the decoded URLs.
        let decoded = html.replace("&#x2F;", "/").replace("&amp;", "&");
        assert!(decoded.contains(
            "data-more-src=\"/workflow/items?session_id=s&view=all&list=timeline&offset=10&limit=20"
        ));
        // Without scripts the control reloads with a longer list and keeps the view.
        assert!(decoded.contains(
            "href=\"/workflow?session_id=s&view=all&show_events=29&return_to=%2Fworkflow#timeline\""
        ));
        // Tasks are numbered in the order they started, and details wait until opened.
        let tasks = &html[html.find("id=\"tasks\"").unwrap()..];
        assert!(tasks.find("Task 1").unwrap() < tasks.find("Task 2").unwrap());
        assert!(tasks.contains("Open task details"));
        assert!(!html.contains("Revision history"));
    }

    #[test]
    fn show_more_returns_the_next_rows_and_task_details_on_request() {
        let session = busy_session();
        let mut query = WorkflowQuery {
            session_id: Some("s".into()),
            list: Some("prompts".into()),
            offset: Some(2),
            ..WorkflowQuery::default()
        };
        let body = workflow_fragment(&session, &query).unwrap();
        let html = body["html"].as_str().unwrap();
        assert_eq!(count(html, "class=\"row-item prompt-row\""), 3);
        assert!(html.contains("Prompt number 3") && !html.contains("Prompt number 2"));
        let more = body["more_html"].as_str().unwrap();
        assert!(more.contains("Showing 5 of 5 prompts") && !more.contains("Show "));

        query.list = Some("timeline".into());
        query.offset = Some(10);
        query.view = Some("all".into());
        let body = workflow_fragment(&session, &query).unwrap();
        assert_eq!(
            count(body["html"].as_str().unwrap(), "<li data-category="),
            19
        );

        query.list = Some("task".into());
        query.task_id = Some("t3".into());
        let body = workflow_fragment(&session, &query).unwrap();
        let html = body["html"].as_str().unwrap();
        assert!(html.contains("Todo of task 3") && html.contains("Revision history · 1"));
        assert!(html.contains("Added <time"));

        query.list = Some("other".into());
        assert!(workflow_fragment(&session, &query).is_err());
        query.list = Some("task".into());
        query.task_id = Some("missing".into());
        assert!(workflow_fragment(&session, &query).is_err());
    }

    #[test]
    fn timeline_filters_page_the_whole_session_and_linked_tasks_stay_visible() {
        let session = busy_session();
        let mut query = WorkflowQuery {
            session_id: Some("s".into()),
            event_category: Some("todo".into()),
            view: Some("all".into()),
            ..WorkflowQuery::default()
        };
        assert_eq!(timeline(&session, &query).len(), 4);
        query.event_category = None;
        query.event_q = Some("task 4 todo".into());
        assert_eq!(timeline(&session, &query).len(), 1);
        query.event_q = Some("bash".into());
        query.event_status = Some("succeeded".into());
        assert_eq!(timeline(&session, &query).len(), 16);
        let html = render_session(&session, &query);
        assert!(html.contains("Showing 10 of 16 events"));
        assert!(html.contains("event_q=bash"), "paging keeps the filter");
        assert!(html.contains("value=\"bash\""));
        // A filter change reloads the timeline from the start at its first size.
        let mut reload = query.clone();
        reload.list = Some("timeline".into());
        let body = workflow_fragment(&session, &reload).unwrap();
        assert_eq!(
            count(body["html"].as_str().unwrap(), "<li data-category="),
            10
        );
        assert!(body["more_html"]
            .as_str()
            .unwrap()
            .contains("Showing 10 of 16 events"));

        // A task opened from a link past the first rows is listed and expanded.
        let query = WorkflowQuery {
            session_id: Some("s".into()),
            task_id: Some("t4".into()),
            ..WorkflowQuery::default()
        };
        let html = render_session(&session, &query);
        assert_eq!(count(&html, "class=\"row-item task-row"), 4);
        assert!(
            html.contains("class=\"row-item task-row is-selected\" id=\"task-t4\"><details open")
        );
        assert!(html.contains("Todo of task 4"));
        assert!(html.contains("Showing 4 of 4 tasks"));
    }

    #[test]
    fn orchestration_renders_populated_and_empty_evidence_without_raw_payloads() {
        let registry = UiRegistry::build(Some(&host()), &[contribution()])
            .unwrap()
            .unwrap();
        for rows in [
            vec![],
            vec![
                json!({"event_type":"orchestration.worker_failed","recorded_at_us":1,"payload":{"run_id":"r", "worker_id":"w", "role":"review <script>","exit_code":2,"secret_context":"must not render"}}),
                json!({"event_type":"orchestration.decision_evaluated","payload":{"decision_id":"d","family":"review","cache_hit":false}}),
            ],
        ] {
            let mut context = Context::new();
            decorate(&mut context, "Orchestration");
            for key in ["app_name", "environment", "csrf_token", "request_path"] {
                context.insert(key, "x");
            }
            context.insert("breadcrumbs", &Vec::<Breadcrumb>::new());
            context.insert("admin_navigation", &Vec::<Value>::new());
            context.insert("admin_actions", &Vec::<Value>::new());
            let summary = crate::orchestration::summarize(&rows);
            context.insert("orchestration", &summary);
            context.insert("page_offset", &0);
            context.insert("next_offset", &200);
            context.insert("previous_offset", &0);
            context.insert(
                "diagram",
                &crate::orchestration::diagram(&summary, &[], None),
            );
            let html = registry_tera(&registry)
                .render("audit/orchestration.html", &context)
                .unwrap();
            assert!(html.contains("Orchestration"));
            assert!(!html.contains("must not render"));
            if rows.is_empty() {
                assert!(html.contains("No orchestration activity yet"));
            } else {
                assert!(html.contains("review &lt;script&gt;"));
                assert!(html.contains("failed"));
            }
        }
    }

    #[test]
    fn orchestration_diagram_escapes_metadata_and_links_the_exact_session() {
        let registry = UiRegistry::build(Some(&host()), &[contribution()])
            .unwrap()
            .unwrap();
        let summary = crate::orchestration::summarize(&[
            json!({"event_type":"orchestration.worker_started", "payload":{"run_id":"r", "worker_id":"w", "parent_session_id":"s&other=1", "model":"model <img>", "role":"build"}}),
        ]);
        let directory = vec![
            json!({"session_id":"s&other=1", "session_name":"Session <script>", "model":"parent-model"}),
        ];
        let mut context = Context::new();
        decorate(&mut context, "Orchestration");
        for key in ["app_name", "environment", "csrf_token", "request_path"] {
            context.insert(key, "x");
        }
        context.insert("breadcrumbs", &Vec::<Breadcrumb>::new());
        context.insert("admin_navigation", &Vec::<Value>::new());
        context.insert("admin_actions", &Vec::<Value>::new());
        context.insert("orchestration", &summary);
        context.insert("page_offset", &0);
        context.insert("next_offset", &200);
        context.insert("previous_offset", &0);
        context.insert(
            "diagram",
            &crate::orchestration::diagram(&summary, &directory, None),
        );
        let html = registry_tera(&registry)
            .render("audit/orchestration.html", &context)
            .unwrap();
        assert!(html.contains("Session &lt;script&gt;"));
        assert!(html.contains("model &lt;img&gt;"));
        assert!(!html.contains("parent-model"));
        assert!(html.contains(">Session &lt;script&gt;</option>"));
        assert!(html.contains("onchange=\"this.form.requestSubmit()\""));
        assert!(!html.contains("Show diagram"));
        assert!(!html.contains("Dispatch run"));
        assert!(html.contains("/workflow?session_id=s%26other%3D1"));
        assert!(html.contains("Worker ID"));
        assert!(!html.contains("Session <script>"));
        assert!(!html.contains("model <img>"));
    }

    /// A temporary harness DB root with one mapped and one unmapped target,
    /// read through the real `scripts/board.py`.
    struct BoardFixture {
        directory: std::path::PathBuf,
        boards: std::sync::Arc<Boards>,
    }

    impl BoardFixture {
        fn new() -> Self {
            let directory =
                std::env::temp_dir().join(format!("audit-boards-{}", uuid::Uuid::new_v4()));
            let db = directory.join("db");
            for (id, mapped) in [("demo-1", true), ("demo-2", false)] {
                let root = directory.join(format!("project-{id}"));
                std::fs::create_dir_all(root.join("src")).unwrap();
                for file in ["src/app.py", "src/models.py", "src/views.py"] {
                    std::fs::write(root.join(file), "print('demo')\n").unwrap();
                }
                std::fs::write(root.join("Makefile"), "test:\n\ttrue\n").unwrap();
                let target = db.join("targets").join(id);
                std::fs::create_dir_all(&target).unwrap();
                std::fs::write(
                    target.join("target.state"),
                    format!(
                        "TARGET_ID={id}\nTARGET_ROOT={}\nTARGET_KIND=repo\nLAST_SEEN_AT=2026-10-19T10:00:00Z\n",
                        root.display()
                    ),
                )
                .unwrap();
                if mapped {
                    std::fs::create_dir_all(target.join("board")).unwrap();
                    std::fs::write(
                        target.join("board/board.json"),
                        include_str!("../../../tools/architecture-board/fixtures/firebrik-terminal.board.json"),
                    )
                    .unwrap();
                }
            }
            let boards = std::sync::Arc::new(Boards::new(
                concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/board.py"),
                &db,
            ));
            Self { directory, boards }
        }
    }

    impl Drop for BoardFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    fn page_registry() -> web::Data<UiRegistry> {
        web::Data::new(
            UiRegistry::build(Some(&host()), &[contribution()])
                .unwrap()
                .unwrap(),
        )
    }

    /// `(status, content type, body)` for a GET through a test service.
    macro_rules! get_body {
        ($app:expr, $uri:expr) => {{
            let response = actix_web::test::call_service(
                $app,
                actix_web::test::TestRequest::get().uri($uri).to_request(),
            )
            .await;
            let status = response.status();
            let content_type = response
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            let body = actix_web::body::to_bytes(response.into_body())
                .await
                .unwrap();
            (
                status,
                content_type,
                String::from_utf8_lossy(&body).into_owned(),
            )
        }};
    }

    #[actix_web::test]
    async fn architecture_pages_list_and_serve_boards_from_the_cli() {
        use actix_web::{test, App};
        let fixture = BoardFixture::new();
        let database = fixture.directory.join("audit.sqlite");
        let store = ReportStore::open(database.to_str().unwrap()).unwrap();
        let app = test::init_service(
            App::new()
                .app_data(page_registry())
                .app_data(web::Data::from(fixture.boards.clone()))
                .app_data(web::Data::new(store))
                .configure(config),
        )
        .await;

        // Architecture is a plain navigation item; the sidebar lists no projects.
        let (status, _, html) = get_body!(&app, "/");
        assert_eq!(status, StatusCode::OK, "{html}");
        assert!(html.contains("<a href=\"&#x2F;projects\" title=\"Architecture\">"));
        assert!(!html.contains("/projects/demo-1/board"));

        // The Architecture page links each project to its board.
        let (status, _, html) = get_body!(&app, "/projects");
        assert_eq!(status, StatusCode::OK);
        assert!(html.contains("<h1>Architecture</h1>"));
        assert!(html
            .contains("<a href=\"&#x2F;projects\" title=\"Architecture\" aria-current=\"page\">"));
        assert!(html.contains(
            "<a href=\"&#x2F;\">Workbench</a></li><li><span aria-current=\"page\">Architecture</span>"
        ));
        assert!(html.contains("href=\"/projects/demo-1/board\""));
        assert!(html.contains("state-dot--ready"));
        assert!(html.contains("project-demo-1"));
        assert!(html.contains("project-demo-2"));
        assert!(html.contains("not mapped"));
        assert!(html.contains("data-client-relative=\"2026-10-19T10:00:00Z\""));

        let (status, _, html) = get_body!(&app, "/projects/demo-1/board");
        assert_eq!(status, StatusCode::OK);
        assert!(html.contains("<script src=\"/public/board.js\"></script>"));
        assert!(html.contains("<script src=\"/public/board-page.js\"></script>"));
        assert!(html.contains("href=\"/public/board.css\""));
        assert!(html.contains("data-target=\"demo-1\""));
        assert!(html.contains("class=\"workspace workspace--board\""));
        // The board is reached through Workbench / Architecture / project, with Architecture current in the nav.
        assert!(html.contains("<li><a href=\"/\">Workbench</a></li><li><a href=\"/projects\">Architecture</a></li><li><span aria-current=\"page\">project-demo-1</span></li>"));
        assert!(html
            .contains("<a href=\"&#x2F;projects\" title=\"Architecture\" aria-current=\"page\">"));
        assert!(!html.contains("<a href=\"&#x2F;\" title=\"Workbench\" aria-current"));

        let (status, content_type, body) = get_body!(&app, "/projects/demo-1/board.json");
        assert_eq!(status, StatusCode::OK);
        assert!(content_type.starts_with("application/json"));
        let board: Value = serde_json::from_str(&body).unwrap();
        assert!(!board["nodes"].as_array().unwrap().is_empty());

        let (status, _, body) = get_body!(&app, "/projects/demo-2/board.json");
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["error"],
            "not mapped"
        );

        let (status, _, body) = get_body!(&app, "/projects/demo-1/overlay.json");
        assert_eq!(status, StatusCode::OK);
        let overlay: Value = serde_json::from_str(&body).unwrap();
        assert!(overlay["edited"].is_object());

        let (status, _, body) = get_body!(&app, "/projects/demo-2/state.json");
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["target"],
            "demo-2"
        );

        // A well-formed id that is not registered is a 404, page and data alike.
        for uri in [
            "/projects/nope-9/board",
            "/projects/nope-9/board.json",
            "/projects/nope-9/state.json",
        ] {
            assert_eq!(get_body!(&app, uri).0, StatusCode::NOT_FOUND, "{uri}");
        }
    }

    #[actix_web::test]
    async fn architecture_projects_are_removed_and_restored_with_the_session_token() {
        use actix_session::{storage::CookieSessionStore, SessionMiddleware};
        use actix_web::cookie::Key;
        use actix_web::{test, App};
        let fixture = BoardFixture::new();
        let database = fixture.directory.join("audit.sqlite");
        let store = ReportStore::open(database.to_str().unwrap()).unwrap();
        let app = test::init_service(
            App::new()
                .wrap(SessionMiddleware::new(
                    CookieSessionStore::default(),
                    Key::generate(),
                ))
                .app_data(page_registry())
                .app_data(web::Data::from(fixture.boards.clone()))
                .app_data(web::Data::new(store))
                .configure(config),
        )
        .await;

        let response =
            test::call_service(&app, test::TestRequest::get().uri("/projects").to_request()).await;
        let cookie = response.response().cookies().next().unwrap().into_owned();
        let html = String::from_utf8(test::read_body(response).await.to_vec()).unwrap();
        assert!(html.contains("action=\"/projects/demo-1/remove\""));
        let token = html
            .split("name=\"csrf_token\" value=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap()
            .to_owned();
        let post = |uri: &str, token: &str| {
            test::TestRequest::post()
                .uri(uri)
                .cookie(cookie.clone())
                .set_form([("csrf_token", token)])
                .to_request()
        };

        // A forged form changes nothing.
        let response = test::call_service(&app, post("/projects/demo-1/remove", "forged")).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);

        let response = test::call_service(&app, post("/projects/demo-1/remove", &token)).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers().get("location").unwrap(), "/projects");
        let (_, _, html) = get_body!(&app, "/projects");
        assert!(!html.contains("href=\"/projects/demo-1/board\""));
        assert!(html.contains("href=\"/projects/demo-2/board\""));
        let response = test::call_service(
            &app,
            test::TestRequest::get()
                .uri("/projects")
                .cookie(cookie.clone())
                .to_request(),
        )
        .await;
        let html = String::from_utf8(test::read_body(response).await.to_vec()).unwrap();
        assert!(html.contains("<h2>Removed</h2>"));
        assert!(html.contains("action=\"/projects/demo-1/restore\""));

        let response = test::call_service(&app, post("/projects/demo-1/restore", &token)).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        let (_, _, html) = get_body!(&app, "/projects");
        assert!(html.contains("href=\"/projects/demo-1/board\""));

        let response = test::call_service(&app, post("/projects/nope/remove", &token)).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    const KEY_MINE: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    const KEY_THEIRS: &str = "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";

    /// A stand-in board CLI: two worktree sessions, one owned by `me`, one by `other`.
    fn session_cli(directory: &std::path::Path) -> std::path::PathBuf {
        let script = directory.join("board.py");
        std::fs::write(
            &script,
            format!(
                r#"import json, sys
args = sys.argv
command = args[args.index("--db-root") + 2]
rows = [
  {{"id": "repo-1", "name": "Repo", "root": "/r", "kind": "repo", "state": "ready", "label": "ready", "cards": 4}},
  {{"id": "wt-mine", "name": "wt-mine", "root": "/r-mine", "kind": "worktree", "parent": "repo-1", "branch": "eng-1-mine",
    "state": "ready", "label": "ready", "session_key": "{mine}", "owner": {{"user": "me", "login": None}},
    "task": {{"title": "My <task>", "phase": "build", "run_id": "r1", "live": True, "last_active": "2026-11-05T10:00:00Z"}}}},
  {{"id": "wt-theirs", "name": "wt-theirs", "root": "/r-theirs", "kind": "worktree", "parent": "repo-1", "branch": "eng-2-theirs",
    "state": "ready", "label": "ready", "session_key": "{theirs}", "owner": {{"user": "other", "login": None}}, "task": None}},
]
if command == "list":
    print(json.dumps(rows))
elif command == "focus":
    key = args[args.index("--session") + 1]
    owners = {{"{mine}": ("wt-mine", "me", "eng-1-mine"), "{theirs}": ("wt-theirs", "other", "eng-2-theirs")}}
    if key not in owners or args[args.index("--target") + 1] != owners[key][0]:
        print(json.dumps({{"error": "unknown session"}}))
        sys.exit(3)
    target, user, branch = owners[key]
    print(json.dumps({{"target": target, "board_target": "repo-1", "parent": "repo-1",
        "session": {{"key": key, "owner": {{"user": user, "login": None}}, "branch": branch, "base": "main", "phase": "build", "live": True}},
        "signals": {{}}, "unmapped": [], "summary": "SECRET-SUMMARY"}}))
else:
    sys.exit(2)
"#,
                mine = KEY_MINE,
                theirs = KEY_THEIRS
            ),
        )
        .unwrap();
        script
    }

    #[actix_web::test]
    async fn session_routes_serve_the_owner_and_answer_404_to_everyone_else() {
        use actix_web::{test, App};
        let directory =
            std::env::temp_dir().join(format!("audit-sessions-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let boards = std::sync::Arc::new(Boards::new(session_cli(&directory), &directory));
        let database = directory.join("audit.sqlite");
        let store = ReportStore::open(database.to_str().unwrap()).unwrap();
        let app = test::init_service(
            App::new()
                .app_data(page_registry())
                .app_data(web::Data::from(boards))
                .app_data(web::Data::new(crate::owner::tests::check("me", None)))
                .app_data(web::Data::new(store))
                .configure(config),
        )
        .await;
        let loopback: std::net::SocketAddr = "127.0.0.1:50000".parse().unwrap();
        let stranger: std::net::SocketAddr = "192.168.1.9:50000".parse().unwrap();
        macro_rules! get_from {
            ($peer:expr, $uri:expr) => {{
                let response = test::call_service(
                    &app,
                    test::TestRequest::get()
                        .uri($uri)
                        .peer_addr($peer)
                        .to_request(),
                )
                .await;
                let status = response.status();
                let body = actix_web::body::to_bytes(response.into_body())
                    .await
                    .unwrap();
                (status, String::from_utf8_lossy(&body).into_owned())
            }};
        }

        // The owner gets the page and the document.
        let page = format!("/projects/wt-mine/sessions/{KEY_MINE}");
        let (status, html) = get_from!(loopback, &page);
        assert_eq!(status, StatusCode::OK);
        assert!(html.contains(&format!("data-session-key=\"{KEY_MINE}\"")));
        assert!(html.contains("data-target=\"repo-1\""));
        assert!(html.contains("href=\"/projects/repo-1/board\""));
        assert!(html.contains("eng-1-mine"));
        let (status, body) = get_from!(loopback, &format!("{page}/focus.json"));
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("SECRET-SUMMARY"));

        // An unknown key, someone else's session, a stranger's address and a malformed key all look the same.
        let unknown = format!("/projects/wt-mine/sessions/{}", "C".repeat(32));
        let theirs = format!("/projects/wt-theirs/sessions/{KEY_THEIRS}");
        let (status, unknown_page) = get_from!(loopback, &unknown);
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (_, unknown_json) = get_from!(loopback, &format!("{unknown}/focus.json"));
        for (peer, uri, json) in [
            (loopback, theirs.clone(), false),
            (loopback, format!("{theirs}/focus.json"), true),
            (stranger, page.clone(), false),
            (stranger, format!("{page}/focus.json"), true),
            (
                loopback,
                "/projects/wt-mine/sessions/short".to_owned(),
                false,
            ),
            (
                loopback,
                "/projects/..%2Fx/sessions/short/focus.json".to_owned(),
                true,
            ),
        ] {
            let (status, body) = get_from!(peer, &uri);
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            assert_eq!(
                body,
                if json {
                    unknown_json.clone()
                } else {
                    unknown_page.clone()
                },
                "{uri}"
            );
            assert!(!body.contains("SECRET-SUMMARY") && !body.contains("eng-2-theirs"));
        }

        // The project list shows only the requester's worktrees, and counts the others.
        let (status, html) = get_from!(loopback, "/projects");
        assert_eq!(status, StatusCode::OK);
        assert!(html.contains("tag--main"));
        assert!(
            html.find("tag--main").unwrap() < html.find("eng-1-mine").unwrap(),
            "a worktree is listed under its main folder"
        );
        assert!(html.contains("tag--worktree"));
        assert!(html.contains(&format!("href=\"/projects/wt-mine/sessions/{KEY_MINE}\"")));
        assert!(html.contains("eng-1-mine") && html.contains("My &lt;task&gt;"));
        assert!(!html.contains("eng-2-theirs") && !html.contains(KEY_THEIRS));
        assert!(html.contains("1 worktree started by someone else is not listed."));
        let (_, html) = get_from!(stranger, "/projects");
        assert!(!html.contains("eng-1-mine") && !html.contains(KEY_MINE));
        assert!(html.contains("2 worktrees started by someone else are not listed."));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[actix_web::test]
    async fn invalid_project_ids_are_rejected_before_the_cli_runs() {
        use actix_web::{test, App};
        let directory =
            std::env::temp_dir().join(format!("audit-board-ids-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let marker = directory.join("called");
        let script = directory.join("record.py");
        std::fs::write(
            &script,
            format!("open({:?}, 'a').write('x')\n", marker.display().to_string()),
        )
        .unwrap();
        let boards = std::sync::Arc::new(Boards::new(&script, &directory));
        let app = test::init_service(
            App::new()
                .app_data(page_registry())
                .app_data(web::Data::from(boards))
                .configure(config),
        )
        .await;
        for uri in [
            "/projects/..%2Fx/board.json",
            "/projects/..%2Fx/state.json",
            "/projects/..%2Fx/overlay.json",
            "/projects/..%2Fx/board",
            "/projects/../board.json",
            "/projects/.hidden/board.json",
            "/projects/-rf/board.json",
            "/projects/a%20b/board.json",
        ] {
            assert_eq!(get_body!(&app, uri).0, StatusCode::NOT_FOUND, "{uri}");
        }
        assert!(!marker.exists(), "an invalid id reached the board CLI");
        // The recorder works: a valid id does run it (and its empty output is a gateway error).
        assert_eq!(
            get_body!(&app, "/projects/demo-1/board.json").0,
            StatusCode::BAD_GATEWAY
        );
        assert!(marker.exists());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[actix_web::test]
    async fn pages_render_with_an_empty_architecture_section_when_the_cli_fails() {
        use actix_web::{test, App};
        let boards = std::sync::Arc::new(Boards::new("/nonexistent/board.py", "/nonexistent/db"));
        let app = test::init_service(
            App::new()
                .app_data(page_registry())
                .app_data(web::Data::from(boards))
                .configure(config),
        )
        .await;
        let (status, _, html) = get_body!(&app, "/projects");
        assert_eq!(status, StatusCode::OK);
        assert!(html.contains("title=\"Architecture\""));
        assert!(html.contains("No projects yet"));
        assert_eq!(
            get_body!(&app, "/projects/demo-1/board.json").0,
            StatusCode::BAD_GATEWAY
        );
    }

    #[test]
    fn unlisted_projects_are_named_without_their_hash() {
        assert_eq!(display_name("android-difit-40a227165dc1"), "android-difit");
        assert_eq!(display_name("demo-1"), "demo-1");
        assert_eq!(display_name("-40a227165dc1"), "-40a227165dc1");
    }

    #[actix_web::test]
    async fn board_assets_are_embedded() {
        use actix_web::{test, App};
        let app = test::init_service(App::new().configure(config)).await;
        for (uri, kind, needle) in [
            (
                "/public/board.js",
                "text/javascript",
                "window.ArchitectureBoard",
            ),
            ("/public/board-page.js", "text/javascript", "/state.json"),
            ("/public/board.css", "text/css", ".ab{"),
            ("/public/workbench.js", "text/javascript", "rail-collapsed"),
        ] {
            let (status, content_type, body) = get_body!(&app, uri);
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert!(content_type.starts_with(kind), "{uri}: {content_type}");
            assert!(body.contains(needle), "{uri}");
        }
    }

    const FP: &str = "9f3c1a0000000000000000000000000000000000000000000000000000000001";

    /// A stand-in for `scripts/signals-service.sh`: records each argv and answers
    /// like the signals job CLI, choosing the outcome from the issue key.
    struct AgentsFixture {
        directory: std::path::PathBuf,
        calls: std::path::PathBuf,
        agents: std::sync::Arc<Agents>,
    }

    impl AgentsFixture {
        fn new() -> Self {
            let directory =
                std::env::temp_dir().join(format!("audit-agents-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&directory).unwrap();
            let calls = directory.join("calls");
            let job = json!({
                "fingerprint": FP, "target_id": "demo-1", "card_id": "app", "issue_key": "nw#1",
                "issue_title": "<script>alert(1)</script> renew", "status": "running", "owner": "runner",
                "agent": "claude", "session_id": "3b1e6f0c-8d2a-4c57-9a41-72e5d0b9c8aa",
                "worktree": {"path": "/db/worktrees/9f3c1a", "branch": "nw/9f3c1a000000", "base_branch": "main"},
                "machine": "box", "launcher": "background", "updated_at": "2026-10-25T15:33:40Z",
                "last_activity_at": "2026-10-25T15:10:00Z", "observed_at": "2026-10-25T15:33:40Z",
                "difit": {"port": 41234, "pid": 7, "started_at": "2026-10-25T15:33:40Z"},
                "has_diagnosis": false, "error": null
            });
            let script = directory.join("signals.sh");
            let error = |code: &str, exit: u8| {
                format!(
                    "echo '{{\"error\":{{\"code\":\"{code}\",\"message\":\"m\"}}}}'; exit {exit}"
                )
            };
            std::fs::write(
                &script,
                format!(
                    r#"printf '%s\n' "$*" >> '{calls}'
case "$*" in
  *"--issue quota"*) {quota} ;;
  *"--issue conflict"*) {conflict} ;;
  *"--issue bad"*) {bad} ;;
  *"--issue gone"*) {gone} ;;
  *"--issue crash"*) echo boom >&2; exit 1 ;;
  *" analyze "*"--issue old"*) echo '{{"job":{job},"created":false}}' ;;
  *" analyze "*) echo '{{"job":{job},"created":true}}' ;;
  *" list"*) echo '{{"jobs":[{job}],"generated_at":"2026-10-25T15:34:00Z","runner":{{"ticked_at":"2026-10-25T15:20:00Z","pid":9}}}}' ;;
  *" show "*"{FP}"*) echo '{{"job":{job},"diagnosis":null,"difit_running":true,"resume_commands":null}}' ;;
  *" show "*) echo '{{"job":{job},"diagnosis":null,"difit_running":false,"resume_commands":null}}' ;;
  *" takeover "*) echo '{{"job":{job},"resume_commands":{{"local":"cd x && claude --resume y"}}}}' ;;
  *) echo '{{"job":{job}}}' ;;
esac
"#,
                    calls = calls.display(),
                    quota = error("quota", 6),
                    conflict = error("conflict", 4),
                    bad = error("invalid", 5),
                    gone = error("not_found", 3),
                ),
            )
            .unwrap();
            let agents = std::sync::Arc::new(Agents::new(&script, directory.join("db")));
            Self {
                directory,
                calls,
                agents,
            }
        }

        fn calls(&self) -> Vec<String> {
            std::fs::read_to_string(&self.calls)
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect()
        }
    }

    impl Drop for AgentsFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    #[actix_web::test]
    async fn the_agents_page_and_job_json_come_from_the_signals_cli() {
        use actix_web::{test, App};
        let fixture = AgentsFixture::new();
        let app = test::init_service(
            App::new()
                .app_data(page_registry())
                .app_data(web::Data::from(fixture.agents.clone()))
                .app_data(web::Data::new(Boards::new(
                    "/nonexistent/board.py",
                    "/nonexistent/db",
                )))
                .configure(config),
        )
        .await;

        let (status, _, html) = get_body!(&app, "/agents");
        assert_eq!(status, StatusCode::OK, "{html}");
        assert!(html.contains("<h1>Agents</h1>"));
        assert!(html.contains("<a href=\"&#x2F;agents\" title=\"Agents\" aria-current=\"page\">"));
        let architecture = html.find("title=\"Architecture\"").unwrap();
        assert!(
            html.find("title=\"Agents\"").unwrap() > architecture,
            "Agents sits after Architecture"
        );
        assert!(html.contains("ia-chip--run"), "{html}");
        assert!(html.contains(">Analyzing<"));
        assert!(html.contains("claude · 3b1e6f0c…"));
        assert!(html.contains("nw&#x2F;9f3c1a000000"));
        assert!(html.contains(&format!("href=\"/projects/demo-1/board?job={FP}\"")));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;&#x2F;script&gt; renew"));
        assert!(!html.contains("<script>alert(1)"));
        assert!(
            html.contains("<small class=\"ia-quiet\">no activity for 24 min</small>"),
            "an unfinished job quiet past ten minutes is flagged: {html}"
        );
        assert!(
            html.contains(
                "data-runner-stale>The signals service has not checked issue agents for 14 min"
            ),
            "a runner that has not ticked for over two minutes is called out"
        );

        let (status, content_type, body) = get_body!(&app, "/agents.json?target=demo-1");
        assert_eq!(status, StatusCode::OK);
        assert!(content_type.starts_with("application/json"));
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["jobs"][0]["fingerprint"],
            FP
        );
        assert!(fixture
            .calls()
            .last()
            .unwrap()
            .ends_with("list --target demo-1"));

        let response = test::call_service(
            &app,
            test::TestRequest::get()
                .uri(&format!("/projects/demo-1/agents/{FP}.json"))
                .to_request(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers().get("cache-control").unwrap(), "no-store");
        let shown: Value = test::read_body_json(response).await;
        assert_eq!(shown["difit_running"], true);
        assert_eq!(
            fixture.calls().last().unwrap(),
            &format!(
                "jobs --db-root {} show --target demo-1 --job {FP}",
                fixture.directory.join("db").display()
            )
        );

        // The viewer link goes to loopback only while it runs.
        let response = test::call_service(
            &app,
            test::TestRequest::get()
                .uri(&format!("/projects/demo-1/agents/{FP}/difit"))
                .to_request(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            response.headers().get("location").unwrap(),
            "http://127.0.0.1:41234/"
        );
        let other = "b".repeat(64);
        let (status, _, _) = get_body!(&app, &format!("/projects/demo-1/agents/{other}/difit"));
        assert_eq!(status, StatusCode::NOT_FOUND);

        // Malformed ids never reach the CLI.
        let before = fixture.calls().len();
        for uri in [
            "/agents.json?target=..%2Fx",
            "/projects/..%2Fx/agents/9f3c1a.json",
            "/projects/demo-1/agents/9f3c1a.json",
            &format!("/projects/demo-1/agents/{FP}"),
            &format!("/projects/-rf/agents/{FP}.json"),
            "/projects/demo-1/agents/..%2F..%2Fetc/difit",
        ] {
            assert_eq!(get_body!(&app, uri).0, StatusCode::NOT_FOUND, "{uri}");
        }
        assert_eq!(
            fixture.calls().len(),
            before,
            "an invalid id reached the CLI"
        );
    }

    #[actix_web::test]
    async fn agent_actions_need_the_session_token_and_map_cli_errors_to_statuses() {
        use actix_session::{storage::CookieSessionStore, SessionMiddleware};
        use actix_web::cookie::Key;
        use actix_web::{test, App};
        let fixture = AgentsFixture::new();
        let app = test::init_service(
            App::new()
                .wrap(SessionMiddleware::new(
                    CookieSessionStore::default(),
                    Key::generate(),
                ))
                .app_data(page_registry())
                .app_data(web::Data::from(fixture.agents.clone()))
                .app_data(web::Data::new(Boards::new(
                    "/nonexistent/board.py",
                    "/nonexistent/db",
                )))
                .configure(config),
        )
        .await;
        let response = test::call_service(
            &app,
            test::TestRequest::get()
                .uri("/projects/demo-1/board")
                .to_request(),
        )
        .await;
        let cookie = response.response().cookies().next().unwrap().into_owned();
        let html = String::from_utf8(test::read_body(response).await.to_vec()).unwrap();
        let token = html
            .split("data-csrf=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap()
            .to_owned();
        assert!(!token.is_empty());
        let post = |uri: &str, form: Vec<(&str, &str)>| {
            test::TestRequest::post()
                .uri(uri)
                .cookie(cookie.clone())
                .set_form(form)
                .to_request()
        };

        let before = fixture.calls().len();
        for (uri, form) in [
            (
                "/projects/demo-1/agents".to_owned(),
                vec![
                    ("csrf_token", "forged"),
                    ("issue_key", "nw#1"),
                    ("card_id", "app"),
                ],
            ),
            (
                format!("/projects/demo-1/agents/{FP}/stop"),
                vec![("csrf_token", "forged")],
            ),
            (format!("/projects/demo-1/agents/{FP}/difit/start"), vec![]),
        ] {
            let response = test::call_service(&app, post(&uri, form)).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{uri}");
        }
        assert_eq!(
            fixture.calls().len(),
            before,
            "a forged form reached the CLI"
        );

        let analyze = |issue: &'static str| {
            vec![
                ("csrf_token", token.as_str()),
                ("issue_key", issue),
                ("card_id", "app"),
            ]
        };
        let response =
            test::call_service(&app, post("/projects/demo-1/agents", analyze("nw#1"))).await;
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        assert_eq!(response.headers().get("cache-control").unwrap(), "no-store");
        let body: Value = test::read_body_json(response).await;
        assert_eq!(body["job"]["fingerprint"], FP);
        assert!(fixture
            .calls()
            .last()
            .unwrap()
            .ends_with("analyze --target demo-1 --issue nw#1 --card app"));
        let response =
            test::call_service(&app, post("/projects/demo-1/agents", analyze("old"))).await;
        assert_eq!(response.status(), StatusCode::OK, "an existing job");
        let mut again = analyze("old");
        again.push(("reanalyze", "1"));
        test::call_service(&app, post("/projects/demo-1/agents", again)).await;
        assert!(fixture
            .calls()
            .last()
            .unwrap()
            .ends_with("--card app --reanalyze"));
        for (issue, status) in [
            ("quota", StatusCode::TOO_MANY_REQUESTS),
            ("conflict", StatusCode::CONFLICT),
            ("bad", StatusCode::UNPROCESSABLE_ENTITY),
            ("gone", StatusCode::NOT_FOUND),
            ("crash", StatusCode::BAD_GATEWAY),
        ] {
            let response =
                test::call_service(&app, post("/projects/demo-1/agents", analyze(issue))).await;
            assert_eq!(response.status(), status, "{issue}");
            let body: Value = test::read_body_json(response).await;
            assert!(body["error"]["code"].is_string(), "{issue}: {body}");
        }
        let response = test::call_service(
            &app,
            post("/projects/demo-1/agents", analyze("--reanalyze")),
        )
        .await;
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "an option is not an issue key"
        );

        let token_only = || vec![("csrf_token", token.as_str())];
        let response = test::call_service(
            &app,
            post(
                &format!("/projects/demo-1/agents/{FP}/takeover"),
                token_only(),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value = test::read_body_json(response).await;
        assert_eq!(
            body["resume_commands"]["local"],
            "cd x && claude --resume y"
        );
        for (path, words) in [
            ("stop", "stop"),
            ("handback", "handback"),
            ("difit/start", "difit start"),
            ("difit/stop", "difit stop"),
        ] {
            let response = test::call_service(
                &app,
                post(
                    &format!("/projects/demo-1/agents/{FP}/{path}"),
                    token_only(),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert!(
                fixture
                    .calls()
                    .last()
                    .unwrap()
                    .ends_with(&format!("{words} --target demo-1 --job {FP}")),
                "{path}"
            );
        }
        let before = fixture.calls().len();
        for uri in [
            format!("/projects/demo-1/agents/{FP}/fix"),
            format!("/projects/demo-1/agents/{FP}/difit/open"),
            "/projects/demo-1/agents/nothex/stop".to_owned(),
            format!("/projects/..%2Fx/agents/{FP}/stop"),
        ] {
            let response = test::call_service(&app, post(&uri, token_only())).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        }
        assert_eq!(
            fixture.calls().len(),
            before,
            "an unknown action reached the CLI"
        );
    }

    #[test]
    fn job_chips_name_who_holds_the_job() {
        for (status, owner, label, class) in [
            ("queued", "runner", "Queued", ""),
            ("running", "runner", "Analyzing", "run"),
            ("running", "you", "Yours", "you"),
            ("stopped", "you", "Yours", "you"),
            ("diagnosed", "runner", "Diagnosis ready", "ok"),
            ("diagnosed", "you", "Diagnosis ready", "ok"),
            ("ended", "you", "Ended", "end"),
            ("ended", "runner", "Ended", "end"),
            ("stopped", "runner", "Stopped", "warn"),
            ("failed", "runner", "Failed", "hot"),
            ("detached", "runner", "Detached", "hot"),
        ] {
            assert_eq!(
                job_chip(&json!({"status": status, "owner": owner})),
                (label, class),
                "{status} {owner}"
            );
        }
        assert_eq!(
            job_chip(
                &json!({"status": "running", "owner": "runner", "stopping": "2026-10-26T10:00:00Z"})
            ),
            ("Stopping", "run")
        );
        assert_eq!(
            job_chip(
                &json!({"status": "running", "owner": "you", "stopping": "2026-10-26T10:00:00Z"})
            ),
            ("Stopping", "run"),
            "a take-over waiting for the agent's step boundary"
        );
        let now = chrono::Utc::now();
        assert!(agent_row(&json!({"target_id": "../x", "fingerprint": FP}), now).is_none());
        assert!(agent_row(&json!({"target_id": "demo-1", "fingerprint": "x"}), now).is_none());
    }

    #[test]
    fn stale_jobs_and_a_stale_runner_are_flagged() {
        let at = |s: &str| stamp(&json!(s)).unwrap();
        let now = at("2026-10-25T16:00:00Z");
        let job =
            |status: &str, activity: &str| json!({"status": status, "last_activity_at": activity});
        assert_eq!(
            quiet_note(&job("running", "2026-10-25T15:45:00Z"), now).as_deref(),
            Some("no activity for 15 min")
        );
        assert_eq!(
            quiet_note(&job("running", "2026-10-25T15:51:00Z"), now),
            None,
            "nine minutes is fine"
        );
        assert_eq!(
            quiet_note(&job("ended", "2026-10-25T10:00:00Z"), now),
            None,
            "only unfinished jobs"
        );
        assert_eq!(quiet_note(&json!({"status": "running"}), now), None);

        let listed = |ticked: Value, status: &str| json!({"generated_at": "2026-10-25T16:00:00Z", "runner": ticked, "jobs": [{"status": status}]});
        assert_eq!(
            runner_stale(&listed(
                json!({"ticked_at": "2026-10-25T15:58:30Z"}),
                "running"
            )),
            None
        );
        assert!(runner_stale(&listed(
            json!({"ticked_at": "2026-10-25T15:57:00Z"}),
            "diagnosed"
        ))
        .unwrap()
        .contains("for 3 min"));
        assert!(runner_stale(&listed(Value::Null, "running"))
            .unwrap()
            .contains("never checked"));
        assert_eq!(
            runner_stale(&listed(Value::Null, "diagnosed")),
            None,
            "nothing waits on it"
        );
    }

    // `UiRegistry` keeps its Tera private; render the same template set directly
    // so the test checks the exact embedded sources.
    fn registry_tera(_registry: &UiRegistry) -> tera::Tera {
        let mut tera = tera::Tera::default();
        tera.add_raw_templates(HOST_TEMPLATES.iter().map(|def| (def.name.0, def.source)))
            .expect("embedded templates parse");
        tera
    }
}
