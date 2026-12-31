# Session analysis

Use the selected session UUID as `captureSessionId` for `network_query` and `test_session_records`. Show the user the editable expression, aggregation settings and effective time window, including time zone. The default spans the session. `minutes` counts backwards from `until` or now. Do not combine it with `since`.

## Choose the right population

For endpoints with **more than five completed calls averaging over one second**, use the entire population.

```json
{"captureSessionId":"<session UUID>","expression":"","aggregate":true,"minCalls":5,"minAverageMs":1000}
```

Read `groups`, grouped by host, method and path. Both thresholds are exclusive. The expression filters individual records before grouping. For **individual slow POSTs** use `duration > 1s AND method = POST` instead. For largest responses sort by response bytes across pages, since record order is by duration.

For numeric nonzero business codes use `status = 200 AND (response.json.code > 0 OR response.json.code < 0)`. A plain inequality against numeric zero can also match strings and null. To inspect a value, take `records[].id` as `recordId`, set `jsonPointer` to `/code` and omit pagination in `test_session_records`. Only set `body` with a pointer. Distinguish `jsonValueError`, a missing record and an actual null value.

## Check coverage

- Advance `offset` by `limit` while `hasMore`. The same offset applies to each list. Counts describe the whole selection and must not be summed across pages.
- For `recordIdsTruncated`, query that host, method and path with the original filters and time window, then page through its records. Preserve the original expression's grouping with parentheses.
- Report missing, pending, unknown and skipped-body counts separately. They can overlap. Avoid inferring success from missing evidence.
- For model traffic use `inspect_ai_session` with `sessionId`, then `streams[].id` as `streamId` if available. Distinguish first byte, token and text. Keep unknown usage unknown. Compare event counts with the returned timeline, which includes at most 100 events per stream. Report unassociated counts without inventing links.
