#!/usr/bin/env sh
# The hook dispatcher end to end with every real plugin (tests/test_hook_plugins.py).
set -eu
ROOT=$(CDPATH='' cd "$(dirname "$0")/.." && pwd -P)
python3 "$ROOT/tests/test_hook_plugins.py"
