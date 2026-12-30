param([switch]$Full)

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)
cargo fmt --all --check
if ($LASTEXITCODE -ne 0) { throw 'Rust formatting failed' }
if ($Full) {
    cargo build --workspace --locked
} else {
    cargo build --locked -p recho-engine
}
if ($LASTEXITCODE -ne 0) { throw 'Rust build failed' }
python -c 'import base64, contextlib, email.policy, http.client, json, traceback, types, urllib.parse, uuid'
if ($LASTEXITCODE -ne 0) { throw 'Engine hook checks require Python 3' }
if ($Full) {
    cargo test --workspace --locked
} else {
    cargo test --workspace --locked --lib --bins -- traffic:: capture:: inspector:: rules:: python:: mcp live_details:: replacement_
}
if ($LASTEXITCODE -ne 0) { throw 'Rust tests failed' }
$previousOpenSSL = $env:RECHO_TEST_OPENSSL
try {
    if (!$env:RECHO_TEST_OPENSSL -and !(Get-Command openssl -ErrorAction SilentlyContinue)) {
        $gitOpenSSL = Join-Path $env:ProgramFiles 'Git\usr\bin\openssl.exe'
        if (!(Test-Path -LiteralPath $gitOpenSSL)) { throw 'Engine tests require OpenSSL in PATH or RECHO_TEST_OPENSSL' }
        $env:RECHO_TEST_OPENSSL = $gitOpenSSL
    }
    if ($Full) {
        node --test engine/server.test.mjs engine/extensions.test.mjs engine/protocol-editors.test.mjs
    } else {
        node --test --test-name-pattern='capture|rule files apply|handwritten resBody|shared Values|rules rewrite streamed|response scripts|API scripts|MCP ' engine/server.test.mjs engine/extensions.test.mjs
    }
    if ($LASTEXITCODE -ne 0) { throw 'Engine integration tests failed' }
} finally { $env:RECHO_TEST_OPENSSL = $previousOpenSSL }
