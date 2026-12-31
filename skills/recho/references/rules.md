# Rules and scripts

For an exact checkout path and method, use this rule. The leading dollar sign excludes subpaths and trailing slashes. This pattern allows any query string, scheme and port. Specify those constraints if needed.

```text
$api.shop.test/v1/checkout includeFilter://m:POST statusCode://503
```

- In a selected test session call `preview_rules` with `sessionId` and `source` to simulate offline. Check hit, overlap, conflict, skipped, missing and omitted counts. Verify matching methods and paths via `test_session_records` using each relevant record ID. A partial preview or no matching sample cannot prove a rule is safe. Stop after a preview-only request.
- Before writing, inspect `rules_list` for name collisions. For a new rule use `rule_workspace_create`. Save the file and any referenced Values together. Leave `file.enabled` false unless activation was requested. Report saved and enabled state separately.
- For example, reference scripts with `reqScript://{tagOrder} resScript://{markResult}`. Use Python `onRequest(context, request)` or `onResponse(context, response)` and return the edited object. JavaScript edits the phase object directly. For display-only changes use `afterReqScript` or `afterResScript` and the corresponding Python hook `afterRequest` or `afterResponse`.
- To edit existing entries, preserve unrelated files, bindings, enabled flags and Values. After authorization, submit the complete revised list with the original snapshot. `rule_files_set.expected` contains the original files, enabled and disabledKinds. `rule_values_set.expected` is the original values array. These writes are separate. On a conflict reload and re-evaluate the diff before continuing. A shared Value can affect enabled rules immediately.
