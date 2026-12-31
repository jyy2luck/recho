# Recho MCP example prompts

[简体中文](mcp-prompts.zh-CN.md) · [Connect to Recho](../README.md#mcp)

In the status bar, choose **MCP → Configure MCP client**. Keep Recho running once connected. Copy a quoted prompt into your assistant, starting with 01 if you're new to Recho. Replace each placeholder, including the square brackets, with your own value. You can also change the example hosts and paths. Leave out tokens, cookies and personal data.

Each example lists the minimum tool scope and the effect of the operation. Use the tool names to check what your client can access. You can leave them out of your prompt. If a tool is missing, check the connection and token before granting more access.

| Minimum scope | What you can do |
| --- | --- |
| `test-sessions` | Analyze non-incognito sessions with a **Test sessions (read-only)** token. Both scopes below also support these tasks. |
| `minimal` | Use the default set of tools for desktop connections. Read live captures and history, send requests and save rules. |
| `all` | Use every tool, including those for editing existing rules and creating temporary request drafts. Requires a token that allows all tools. |

Only tools allowed by both the connection scope and the token are available. Choose a read-only token if you only need to analyze test sessions. Prompts describe your intent. Recho enforces permissions. Findings should include record IDs and identify any gaps in the data.

## Connection and captures

### 01 Check the connection and find a test session

**test-sessions · Read only**　`test_sessions_list`

> Use Recho to list the first 5 available test sessions. Show only session IDs, start and end times, and record counts. If no sessions appear, tell me whether the connection failed or the list is empty. Don't read request bodies.

**Expected** Session IDs you can copy or a clear report on the connection.

**Follow-up** Which session covers the test time I gave you?

### 02 Watch a single action

**minimal · Read only**　`capture_live_status` `capture_live_filter` `capture_live_get_by_id`

> I'm about to click Place order once. Note the current time and Recho's live capture cursor, then tell me when you're ready. Wait until I say “done”. Look only at requests that started during that interval. List the checkout endpoints and record IDs in chronological order. Don't clear captures, replay requests or search history.

**Expected** The assistant signals when it's ready. After the action, it lists requests in order and excludes any that started earlier, even if they just finished.

**Follow-up** Which request actually created the order? What evidence supports that?

### 03 Find a request in the live capture list

**minimal · Read only**　`capture_live_get_by_id`

> Look up entry [number] in Recho's live capture list only. Show the method, path, status code, duration and whether the response is complete. If the entry is missing, stop. Don't substitute a history entry with the same number.

**Expected** The specified live record or a clear message that it couldn't be found.

**Follow-up** Extract only /data/state from the response. If the value is missing, explain why.

### 04 Retrieve a history entry by date

**minimal · Read only**　`history_get_by_id`

> On Recho's History page, look up request [number] under the local date [YYYY-MM-DD]. Give me the start time, path, status code and record UUID. Hide query parameters and authentication details.

**Expected** The date and number match the History page. The number identifies an entry only within that date.

**Follow-up** Does this record show that the request received a complete response?

## Troubleshooting API requests

### 05 Investigate a 409 at checkout

**minimal · Read only**　`capture_live_filter` `capture_live_get_by_id`

> In Recho's current live captures, find the latest POST /v1/checkout that returned 409. Check only the item ID, quantity ordered, stock available and application error details. Show how you calculated the shortfall. If you can't tell, list the missing fields.

**Expected** The failed request's record ID, relevant fields and a conclusion supported by the evidence.

**Follow-up** How did the quantity differ in the previous successful order for the same item?

### 06 Find application errors in HTTP 200 responses

**test-sessions · Read only**　`network_query` `test_session_records`

> In Recho test session [session ID], find requests that returned HTTP 200 with a nonzero numeric code field in the JSON response. Show the query, time window and record IDs. Report unparseable responses, missing fields and pending requests separately.

**Expected** Count application errors and unknowns separately. Use status = 200 AND (response.json.code > 0 OR response.json.code < 0) to exclude strings and null.

**Follow-up** Which endpoints repeatedly returned the same error code?

### 07 Inspect one JSON field

**test-sessions · Read only**　`test_session_records`

> In Recho test session [session ID], read only the response field /items/0/quantity from record [record UUID]. Give me its value and type without printing the full response. Stop if the record doesn't belong to this session.

**Expected** The answer distinguishes zero, null, a missing path and a record outside the session.

**Follow-up** What's the value at the same path in the request?

### 08 Find past failures on the same path

**minimal · Read only**　`history_list`

> Search only Recho's saved history, newest first. Find up to 5 failed POST requests with the exact path /v1/checkout. Count HTTP status codes of 400 or higher as failures. Show timestamps, status codes and record UUIDs. Omit the bodies.

**Expected** The assistant checks the method and path on each page until it finds 5 matches or reaches the end of the available history.

**Follow-up** When did most of these failures occur?

## Performance and test reports

### 09 Find frequently called slow endpoints

**test-sessions · Read only**　`network_query`

> In Recho test session [session ID], group all completed requests by host, method and path. Find endpoints called more than 5 times with an average duration above 1 second. Include fast requests when calculating the average. Sort by average duration, slowest first. Show call counts, average and maximum durations, representative record IDs, the query and the time window.

**Expected** The calculation includes fast samples. Groups with exactly 5 calls or an average of exactly 1 second are excluded.

**Follow-up** How much does the slowest request affect the group's average?

### 10 Find individual slow requests

**test-sessions · Read only**　`network_query`

> In Recho test session [session ID], find POST requests that each took more than 1 second. List the 10 slowest with their paths, status codes and record IDs. Include the actual time window and the number of pending requests.

**Expected** One row per request, including repeated calls to the same endpoint.

**Follow-up** Which slow requests also returned server errors?

### 11 Investigate possible duplicate calls

**test-sessions · Read only**　`network_query` `test_session_records`

> Check Recho test session [session ID] for repeated calls to /v1/checkout. Sort them by start time and method. Compare /orderId in adjacent request bodies without revealing the order IDs. Separate likely retries, different orders and cases with insufficient evidence.

**Expected** Time gaps, record IDs and the reason for each classification. A shared path alone doesn't establish that an order was placed twice.

**Follow-up** Which repeated calls followed a timeout or failure?

### 12 Find large responses

**test-sessions · Read only**　`network_query`

> In Recho test session [session ID], find responses larger than 1048576 bytes. Check every page of results and list the 10 largest by response size in bytes. Include the host, path, duration and record ID.

**Expected** Results are ranked by response size, with any unread pages or unavailable data identified.

**Follow-up** Did the same path return large responses repeatedly?

### 13 Write a network report for one test session

**test-sessions · Read only**　`test_session_records` `network_query`

> Write a short network report for Recho test session [session ID]. Include the time window, total records, separate counts of HTTP 4xx and 5xx responses, the 3 slowest requests and any anomalies worth investigating. Report the missing count and list pending and unknown records separately. Cite record IDs where available.

**Expected** The report explains how the counts were calculated and cites evidence. It clearly identifies an empty session.

**Follow-up** Which two issues should I investigate first, and why?

## Comparisons and AI requests

### 14 Compare tests across two versions

**test-sessions · Read only**　`compare_test_sessions` `compare_capture_fields`

> In Recho, compare [new session ID] against the baseline [old session ID]. List endpoints that appeared or disappeared and those whose call counts or status codes changed. For anomalous requests with a unique match, check how the response fields changed and cite both record IDs. Report timing differences as observations only.

**Expected** The report distinguishes matched requests, requests without a unique match and missing data.

**Follow-up** Which differences warrant new regression tests?

### 15 Compare two environments

**test-sessions · Read only**　`compare_test_sessions`

> Compare Recho sessions [session A ID] and [session B ID]. Treat [host A] on the left and [host B] on the right as the same service. Pair repeated calls using /orderId in the request body. List status codes on both sides and flag records without a unique match. Keep order IDs hidden.

**Expected** The report states the host mapping and matching method. It avoids pairing requests by sequence alone.

**Follow-up** After mapping the hosts, which paths appeared on only one side?

### 16 Compare two response structures

**test-sessions · Read only**　`compare_capture_fields` `test_session_records`

> Compare record [left record UUID] in Recho session [left session ID] with record [right record UUID] in session [right session ID]. List only added or removed response fields, type changes and differences in response header names. Omit values. If either body is incomplete, explain which comparisons are limited.

**Expected** Field paths and a clear statement of how complete the comparison is.

**Follow-up** Check the actual values of /data/status on both sides and nothing else.

### 17 Measure the wait for the first AI output

**test-sessions · Read only**　`inspect_ai_session`

> Inspect model streams in Recho test session [session ID]. For each stream, show time to first byte, first token and first text, plus total duration. Include model names and record IDs. Keep unknown timings marked as unknown and omit conversation content.

**Expected** Timing metrics appear separately. Unrecognized streams aren't counted as taking zero time.

**Follow-up** Which streams had a long wait after the first byte arrived?

### 18 Review tool events and token usage

**test-sessions · Read only**　`inspect_ai_session`

> Use Recho to summarize input and output token counts and the tool event timeline for each model stream in test session [session ID]. Report the count of unlinked events, any timeline truncation and missing usage data. Cite linked record IDs without showing prompts or tool arguments.

**Expected** The summary counts only observed usage and explains how much of the session the data covers.

**Follow-up** When did tool events occur in the longest-running stream?

## Rules and scripts

### 19 Preview a 503 rule offline

**test-sessions · Read only**　`test_session_records` `preview_rules`

> In Recho test session [session ID], preview a rule offline that returns 503 only for POST requests to api.shop.test/v1/checkout. Show the rule text, matching records and counts of records with overlaps, conflicts or skipped operations. Don't save or enable the rule or send requests.

**Expected** A draft using $api.shop.test/v1/checkout for an exact path match, with evidence from the preview. If nothing matches, the assistant explains the limits of the sample.

**Follow-up** Did the rule match any records outside the intended path?

### 20 Create a disabled mock rule

**minimal · Local write**　`test_session_records` `preview_rules` `rules_list` `rule_workspace_create`

> First preview a rule on Recho session [session ID] that returns 503 only for POST requests to api.shop.test/v1/checkout. Once you've confirmed it matches the target with no unexpected matches or conflicts, save it as a new disabled rule named “Checkout service unavailable”. If the results are incomplete or that name is already in use, stop and explain.

**Expected** Confirmation that the rule was saved and remains disabled, or a specific reason why it couldn't be saved.

**Follow-up** Which other requests should I test before enabling the rule?

### 21 Save request and response scripts

**minimal · Local write**　`rules_list` `rule_workspace_create`

> In Recho, write a Python request script to add an X-Debug header and a JavaScript response script to add an X-Recho header for api.shop.test/v1/checkout. Set both values to checkout. Check for naming conflicts, then save both scripts together with a new disabled rule that references them. Leave existing entries untouched.

**Expected** Both scripts and one disabled rule are saved together. The assistant reports their names and how the rule references them.

**Follow-up** How can I change only what appears in the capture view while keeping the transmitted content intact?

### 22 Narrow an existing rule's match conditions

**all · Local write**　`rules_list` `rule_files_set`

> Read the Recho rule file [folder and rule name] and restrict its checkout rule to POST. Show me the diff first and wait for my confirmation before saving. Preserve other rules, script references and enabled states. If someone else makes a change in the meantime, stop and show me an updated diff.

**Expected** The first reply contains only the diff. After confirmation, the assistant saves against the original snapshot and stops on a conflict.

**Follow-up** Verify that the matching method was the only change saved.

## API debugging

### 23 Create a temporary draft from a capture

**all · Local draft**　`rest_http_create_from_capture` `rest_http_open`

> In Recho, turn capture [record UUID] into a temporary HTTP request draft and open it in the editor for me to review. Don't send it or save it to a collection. Omit credentials from your reply.

**Expected** A draft opens in the editor without generating a network request.

**Follow-up** Which fields should use environment variables?

### 24 Save or verify a test endpoint

**minimal · Local write**　`collection_paths` `collection_api_create`

> In Recho, find the existing collection [collection path] and save curl 'https://api.shop.test/v1/health' -H 'X-Test-Run: {{runId}}' there. Don't send the request, create an environment or store secrets. Check variable dependencies and tell me what's missing. If the path doesn't exist, list possible matches first.

**Expected** The save location and variable check results. Saving the request doesn't verify that the endpoint works.

**Follow-up** To test the endpoint, confirm the test address first, then ask separately, “Send one GET request to my authorized test address [full URL] only. Don't retry. Report the status code and duration, and hide authentication details.” This step uses the network.
