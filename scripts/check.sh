#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --all --check
if [[ ${1:-} == --full ]]; then
    cargo build --workspace --locked
else
    cargo build --locked -p recho-engine
fi
# Warm the same interpreter used by engine hooks before their execution deadlines.
/usr/bin/python3 -c 'import base64, contextlib, email.policy, http.client, json, traceback, types, urllib.parse, uuid'
if [[ ${1:-} == --full ]]; then
    cargo test --workspace --locked
    node --test engine/server.test.mjs engine/extensions.test.mjs engine/protocol-editors.test.mjs
else
    cargo test --workspace --locked --lib --bins -- traffic:: capture:: inspector:: rules:: python:: mcp live_details:: replacement_
    node --test --test-name-pattern='capture|rule files apply|handwritten resBody|shared Values|rules rewrite streamed|response scripts|API scripts|MCP ' engine/server.test.mjs engine/extensions.test.mjs
fi
