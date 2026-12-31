<h1 align="center">Recho</h1>

<p align="center">
  <a href="https://github.com/jyy2luck/recho/actions/workflows/check.yml?query=branch%3Amain+event%3Apush"><img src="https://img.shields.io/github/actions/workflow/status/jyy2luck/recho/check.yml?branch=main&amp;event=push&amp;label=CI&amp;logo=github&amp;logoColor=white" alt="CI status on main"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-green" alt="License MIT or Apache-2.0"></a>
  <a href="https://github.com/jyy2luck/recho/releases/latest"><img src="https://img.shields.io/badge/macOS-12%2B-black?logo=apple&amp;logoColor=white" alt="macOS 12 or later"></a>
  <a href="https://github.com/jyy2luck/recho/releases/latest"><img src="https://img.shields.io/badge/Windows-x64-0078D4" alt="Windows x64"></a>
</p>

<p align="center"><b>A lightweight HTTP debugger and API client with a built-in MCP server.</b><br>
Capture traffic, write rules, and test APIs alongside your coding assistant.</p>

<p align="center"><b>English</b> · <a href="README.zh-CN.md">简体中文</a></p>

<p align="center"><a href="docs/recho-user-guide.html"><b>Recho User Guide</b></a> · Download the HTML file, open it in a browser and select English.</p>

<p align="center"><a href="https://github.com/jyy2luck/recho/releases/latest"><b>Download</b></a> · <a href="#mcp">MCP</a> · <a href="#advanced-filters">Filters</a> · <a href="#rule-editor">Rules</a> · <a href="#python-and-javascript">Scripts</a> · <a href="#api-testing">API testing</a> · <a href="#quick-start">Quick start</a></p>

Recho runs on **Windows and macOS**. The native GPUI interface and Rust proxy engine share one process. On Windows, unzip the portable build and run a single `recho.exe`.

<p align="center"><b>10.82 MiB ZIP</b> · <b>23.71 MiB executable</b> · <b>~2,066 requests/s</b><br>
<a href="#performance">Three-hour macOS capture comparison and Windows throughput</a></p>

## MCP

Connect **Codex, Claude Code, or Cursor** to Recho’s built-in Model Context Protocol (MCP) server. Your assistant can inspect live traffic, search history, define rewrite rules, write Python or JavaScript hooks, and send HTTP requests to check the results.

Click **MCP → Configure MCP client** in the status bar, choose your client, and follow the setup instructions. Keep Recho running. To check the connection in any scope, ask your assistant to validate `status >= 400` with `network_query` and `validateOnly=true`. A successful check returns `valid=true` without reading captures.

Open **MCP guide** in the configuration dialog, choose a scenario and click **Copy prompt**. You can also browse [24 example prompts](docs/mcp-prompts.md) online or try the checkout examples below. The `minimal` scope allows sending requests and creating rules. For read-only access to test sessions, use a **Test sessions (read-only)** token.

| Goal | Ask your assistant |
| --- | --- |
| Diagnose a failure | Find the latest `POST /v1/checkout` that returned `409`. Which item was short on stock, and by how much? |
| Find slow endpoints | In this test session, find endpoints called more than five times with an average duration above one second. Show the query and capture IDs. |
| Reproduce an outage | Create a disabled rule that returns `503` only for POST requests to `api.shop.test/v1/checkout`. |
| Add debugging hooks | For `api.shop.test/v1/checkout`, add an `X-Debug` request header with Python and an `X-Recho` response header with JavaScript. Save both with a new rule and leave it disabled. |

The MCP tool `rule_workspace_create` saves a rule and its referenced scripts together. Rules created this way default to **off**, so you can review them before enabling them. Connected clients can read sensitive traffic and send requests. Grant access only to clients you trust.

Use `network_query` to turn a question about a selected non-incognito test session into an editable expression such as `duration > 1s AND method = POST`.

Use `compare_test_sessions` to compare two test sessions and `compare_capture_fields` to inspect a scoped request or response pair by field path.

Use `inspect_ai_session` to summarize observed model stream timings, tool links, and token usage for one test session. The summary contains capture IDs and timeline metadata.

Use `preview_rules` to test a rule draft offline against original evidence in one test session. It reports hits, overlaps, conflicts, and operations skipped during simulation.

### Install the optional Recho Skill

The [Recho Skill](skills/recho/SKILL.md) guides your assistant through capture selection, latency analysis, session comparisons and rule previews. It uses your existing MCP connection and permissions.

At the bottom of **MCP guide**, select Codex, Claude Code or Cursor on this computer. Click **Install Recho Skill…** and confirm the destination. Recho installs the bundled files offline, leaves existing directories intact and writes no access tokens.

For manual installation, copy the entire [skills/recho](skills/recho) directory, including `references` and `agents`, into the client's skills directory. The resulting path is `~/.agents/skills/recho/` for [Codex](https://developers.openai.com/codex/skills/), `~/.claude/skills/recho/` for [Claude Code](https://code.claude.com/docs/en/skills) or `~/.cursor/skills/recho/` for [Cursor](https://cursor.com/docs/context/skills). Check for existing customizations before replacing a skill. Start a new conversation and try “Use Recho to watch my next checkout only. Tell me when you're ready. Don't replay requests.”

## Advanced filters

A checkout fails intermittently. Open **Filters** and combine conditions to catch both HTTP errors and failures reported inside a successful response.

- **Match all (AND)** — the URL contains `/v1/checkout` and the method is `POST`.
- **Add a nested group (OR)** — the status is `409` or the response body contains `INSUFFICIENT_STOCK`.

Drag conditions between groups, match headers and bodies with regular expressions, and save the search for the next run. Use **Auto highlight** to flag matching rows while keeping the surrounding traffic visible.

Turn on **Incognito** to keep new captures in memory. Turn it off to save subsequent captures to history.

## Rule editor

If you use **Whistle**, the workflow will feel familiar. Write a URL pattern followed by actions in **Rules**. Store reusable JSON, response bodies, and scripts in **Values**. Type `{` after an action to see available entries, or insert a snippet and press Tab to step through its fields.

```text
$api.shop.test/v1/checkout includeFilter://m:POST statusCode://503
api.shop.test/v1/stock resDelay://800
```

The leading `$` restricts the first rule to the exact checkout path. Only POST requests to that path receive `503`. The second delays stock responses by 800 ms. You can also redirect an endpoint to a local server, serve a saved response with `file://{stock.json}`, or pause a request at a breakpoint and edit it before forwarding.

[Rewrite rule reference (中文)](docs/rewrite-rules.md)

## Python and JavaScript

Disable the `503` rule first. Save the two scripts below in **Values** and reference them in one rule to handle the request in Python and the response in JavaScript.

```text
api.shop.test/v1/checkout reqScript://{tagOrder} resScript://{markResult}
```

**Python · `tagOrder`** adds a header before forwarding the request.

```python
def onRequest(context, request):
    request.headers["X-Debug"] = "checkout"
    return request
```

**JavaScript · `markResult`** tags the response before it reaches the client.

```javascript
response.headers["X-Recho"] = "checkout";
```

For display-only changes, use `afterReqScript` or `afterResScript`. You can reformat a captured body for inspection while preserving the original traffic for replay and export. [Script hooks and console (中文)](docs/script-rules.md)

## API testing

Turn a capture into a repeatable test with a **Postman-style** workflow. Choose **Edit and resend** on the original `409` request. If the response shows three units requested and two available, change the quantity to two and send it to your test server with the `503` rule off.

Save the request to a collection, use `{{baseUrl}}/v1/checkout` to switch environments, and add a post-response JavaScript test.

```javascript
pm.test("Checkout confirmed", () => {
  assert(pm.response.code === 200);
  assert(pm.response.json().status === "confirmed");
});
```

- Import Postman collections and export Postman v2.1 JSON. Share pre-request and post-response scripts across a collection or override them for one request.
- Send HTTP and raw HTTP requests, exchange WebSocket messages, or load Protobuf definitions to call gRPC methods.
- Compare captures, copy a request as cURL, or import and export HAR files. Remove credentials before sharing.

### Run a collection in CI

Export a plan from **Collection Runner**. Pass an optional `--env` JSON object of variable values, such as `{"baseUrl":"http://127.0.0.1:8080"}`. `--report` saves the redacted JSON report to disk. Without it, the runner writes the report to standard output.

On Windows, wait for the desktop executable and return its exit code from the CI step.

```powershell
$rechoRun = Start-Process -FilePath '.\recho.exe' -ArgumentList '--run-collection "checkout plan.json" --env "test env.json" --report "report.json"' -Wait -PassThru -ErrorAction Stop
exit $rechoRun.ExitCode
```

On macOS, invoke the executable inside the app bundle.

```sh
./recho.app/Contents/MacOS/recho --run-collection "checkout plan.json" --env "test env.json" --report "report.json"
```

Exit code `0` means the run passed, `1` means a step failed, and `2` means the runner could not read, validate, or write its inputs or report. For tracking checks, set `tracking.source` to `request` when the event batch is in the outgoing body.

### Turn session differences into checks

In **Debug → Test Sessions**, find runs by project, version and test case. Compare baseline A with candidate B and inspect the rule snapshot diff. Open an endpoint to save A’s request count, including zero. The check runs whenever you use that session as A. A running or incomplete B yields a pending result.

Select a B record to send a status, duration limit or JSON response field change to **Collection Runner**. Pick a step or confirm creating one from a regular HTTP capture. Click a step to edit assertions, extractions and dependencies. Export the plan for reuse. Plans can contain credentials. Review them before sharing, as only reports are redacted.

### Check multiple event batches

Add the following block to the final HTTP step. The runner waits one second before sending that request, then checks the response arrays from an earlier step named `firstBatch` and the current step in the same dataset row. Each page must have one show followed by one exit within five seconds.

```json
{
  "tracking": {
    "includeSteps": ["firstBatch"],
    "waitMs": 1000,
    "eventsPointer": "/events",
    "eventNamePointer": "/name",
    "timestampPointer": "/timeMs",
    "rules": [
      {"event": "page_show", "groupBy": "/pageId", "count": 1},
      {"event": "page_exit", "groupBy": "/pageId", "count": 1, "after": "page_show", "windowMs": 5000}
    ]
  }
}
```

List earlier HTTP steps once in execution order in `includeSteps`. Only those batches and the current batch are checked, up to 4,096 events in total. Each event retains its one-based `stepIndex` and zero-based `eventIndex`. Order follows steps and batch positions. `waitMs` delays the current request by up to 60,000 ms. `windowMs` uses nonnegative integer event timestamps in milliseconds, measured from the latest preceding event in the same group, inclusive of the upper limit.

If the desktop app cannot open the history database, it uses a separate temporary database and shows a status warning. Export any evidence you need before quitting. The original database is never automatically replaced.

## Performance

### Three hours of capture on macOS

On the same M1 Max with 32 GiB of memory, Recho and Whistle each proxied **64,800 local HTTP requests**. Every response matched the request body byte for byte. The workload combined 8 KiB requests, bursts of 20 concurrent requests and 1, 5 and 10 MiB payloads.

In this run, Recho used **51% less memory on average** and **62% less CPU time**. Whistle had shorter round trips. For 10 MiB payloads in the large-request phase, p95 was **26.09 ms** for Whistle and **79.92 ms** for Recho.

| Three hours under load | Recho 0.2.1 | Whistle Client 1.6.17 |
| --- | ---: | ---: |
| Mean physical footprint | 297.5 MiB | 607.5 MiB |
| Peak sampled footprint | 862.1 MiB | 1,237.2 MiB |
| Mean CPU (100% = one core) | 2.05% | 5.42% |
| CPU time | 220.9 s | 585.0 s |
| Overall p50 / p95 round trip | 14.38 / 32.47 ms | 6.18 / 12.52 ms |

![Memory and CPU over time. Blue bands mark large requests and gray bands mark five minutes of idle time at each end.](docs/benchmarks/macos/usage.svg)

The sampler measured each desktop app and its descendants every five seconds. The table excludes idle time. Recho ran in isolated mode with in-memory capture. Whistle used a fresh profile. Body retention and disk caching differ between clients. Each ran once on HTTP loopback.

[Phase results, direct baseline and reproduction steps](docs/benchmarks/macos/) · [Raw CSV files](docs/benchmarks/macos/data/)

### Windows x64 throughput

The Windows x64 release build at [`069452f`](https://github.com/jyy2luck/recho/commit/069452f9aa495a981b112e464c5b54c48695298b) handled **about 2,066 requests/s** in a local HTTP echo test, measured as the median of three runs. Every response matched the payload sent.

<details>
<summary>Test conditions and results</summary>

Windows 11 Pro, AMD Ryzen 5 9600X, Recho in isolated mode with in-memory capture. One Python client sent sequential HTTP/1.1 POST requests through Recho to a local echo server. Each request and response carried 1 KiB. After 100 warm-up requests, the client timed three runs of 1,000 requests each.

| Run | Requests/s | Median round trip | p95 round trip |
| --- | ---: | ---: | ---: |
| 1 | 2,138 | 0.47 ms | 0.56 ms |
| 2 | 1,950 | 0.47 ms | 0.61 ms |
| 3 | 2,066 | 0.46 ms | 0.62 ms |

These round trips include the client, proxy, and server on the same machine. TLS, disk-backed history, concurrent clients, and external network latency were outside this test.

</details>

## Quick start

1. [Download Recho](https://github.com/jyy2luck/recho/releases/latest) for Windows x64 (installer or portable ZIP) or macOS (Apple silicon and Intel). Release builds may differ from this branch.
2. Open **Settings → Connection & proxy**. Enable the system proxy or point your test client’s HTTP proxy at the address shown. For a phone, use the computer’s LAN address on the same Wi-Fi network.
3. Send a request and select it in **Capture**. Inspect the headers and switch between JSON, Tree, Raw, and Hex views.

**HTTPS** requires trusting Recho’s CA on the test device and enabling SSL proxying for the target domain. Only inspect traffic you’re authorized to access. Use passthrough for apps with certificate pinning.

## License

Original code and documentation are available under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your choice. The [brand terms](LICENSE-BRAND) cover the Recho name and icon. Redistributed modified builds must use a different name and icon. See [NOTICE](NOTICE) for third-party licenses.
