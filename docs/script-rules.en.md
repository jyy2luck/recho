# Script rules

In **Rule resources**, choose **New script**, select Python or JavaScript and save the script. Open **Rules** to write a match condition and an action.

| Action | When it runs |
| --- | --- |
| `reqScript://{A.check}` | Before forwarding the request upstream |
| `resScript://{A.format}` | After receiving the response and before sending it to the client |
| `afterReqScript://{A.inspect}` | After forwarding the request, for the capture display only |
| `afterResScript://{A.decode}` | After the response completes, for the capture display only |

```text
api.example.com/search reqScript://{A.check} resScript://{A.format}
```

Start each line with a domain, a URL or `*`. Each of the four script actions can appear once per line. Use `includeFilter://m:POST` or `excludeFilter://m:POST` to filter by request method. Use blank lines to separate sections and start comments with `#`.

`{A.check}` refers to the script named `check` in folder A. Use `{A.test.check}` for a nested folder or `{check}` for an item at the root. If the root contains a resource named `A.check`, use `{/A/check}` to specify the folder explicitly. The script resource determines the language. Multiple rules can reference a script. Saving a script updates all enabled rules that reference it.

To display decoded responses in desktop captures, use `afterResScript://{A.decode}` with the Python entry point `afterResponse(context, response)`. Access the original request through `response.request`. Use `afterRequest(context, request)` for the request display. In JavaScript, change the rule action and continue working with the request or response object directly.

Post-processing runs in the background on fully captured messages. Body and header changes appear in the comparison tabs. If a script fails or its cached result expires, the UI shows the transmitted content. Replays, archives and exports use the transmitted data. Display copies stay in memory only. Avoid logging keys or plaintext in scripts.

Python uses `onRequest(context, request)` and `onResponse(context, response)`. JavaScript reads and modifies the current `request` or `response` object directly. Open the **Script console** or **Python environment** from **Rule tools**.

For capture rules, Python and JavaScript can each run up to four scripts concurrently. Their default timeouts are 5,000 ms and 100 ms respectively, including queue time. After a timeout the script console shows the duration of each stage. Native JavaScript functions may continue running after the timeout. They occupy a slot until they finish, and Recho discards their results.

By default, Python reuses a process when the rule file, script resource, source code, interpreter and execution stage match. Each run reloads the script source. Imported modules may retain state. Recho retires the process after 120 seconds of inactivity or 256 calls. Incognito mode starts a fresh process for each run.

Append a property to the end of a rule line to change how its scripts run.

| Property | Effect |
| --- | --- |
| `lineProps://noPythonReuse` | Start a new Python process for each run to isolate module state. |
| `lineProps://passOnScriptError` | On timeout or exception, log the error, keep the message as it was before the script ran and continue with subsequent rules. If a Python script explicitly returns `None` or message validation fails, processing still stops. |

By default, a script failure stops the request. Use `passOnScriptError` only for debugging rules where forwarding the original content is acceptable. Keep the default behavior for redaction and access control.

Both `minimal` and `all` MCP scopes support `rules_list` to read the workspace and `rule_workspace_create` to save a new rule and its scripts together. Provide the rule name and text in `file`, and the name, language and source of each script in `values`. New rules are disabled by default. Set `file.enabled` to `true` to enable a rule when saving.

Replacing existing content requires the `all` scope. Read the original snapshot with `rules_list`, then submit the full updated list, including unchanged entries. For `rule_files_set`, pass an object containing the original `files`, `enabled` and `disabledKinds` as `expected`. For `rule_values_set`, pass the original `values` array as `expected`.

JavaScript scripts use `body` for text and Base64-encoded `bodyBase64` for binary content. Delete the old field before switching body types. The AES encryption and decryption templates use Recho’s built-in AES-CBC and PKCS#7 support.

Press `Ctrl+S` or `Cmd+S` to save the current item. Double-click a rule or script name to pin its preview tab. Click a rule’s switch or press Space while its row has focus to toggle it. Enabled rules run their matching rewrite and script actions.
