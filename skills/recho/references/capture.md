# Capture selection

## Observe one action

1. Before the action call `capture_live_status` with `{"cursorOnly":true}` and note the start time. Keep the returned `sessionCursor`. If the user will perform the action, say when ready and wait for their signal.
2. Call `capture_live_filter` with `query` (empty string for all), `after` set to that cursor and `fields` such as `["id","liveId","method","url","startedAt","status","responseFinishedAt"]`. Set `finishedOnly` only if pending requests should be excluded. For an expected response, use a bounded `waitMs`.
3. Continue with the returned cursor while `hasMore`. The cursor includes updates to earlier requests. Deduplicate by record UUID, keep the latest state, and check `startedAt` against the action window. Account for clock differences if Recho is remote. A timeout means no matching update was seen. An expired cursor breaks continuity, so report the gap.
4. Inspect only relevant IDs with `capture_live_get_by_id` and `liveOnly=true`. Explain the ordering and evidence for any dependency. Exclude unrelated traffic from the report.

## Look up existing traffic

| Scope | Selection |
| --- | --- |
| Live only | `capture_live_filter` for text, or `capture_live_get_by_id` with `liveOnly=true`. Query alone returns an array. With optional arguments read `sessions`. |
| Saved only | `history_get_by_id` takes the History sidebar's local date and numeric ID. `history_list` returns a newest-first array. Increment offset by page size until a short page. Verify method and URL path after matching text. |
| No source specified | `capture_search` for text, `capture_live_get_by_id` for an ID. Both try live first, then saved history on a miss. This does not establish the latest match across both sources. |

For a JSON value use `jsonPointer` such as `/data/items/0/id` with `body` set to request or response. BodyComplete describes captured bytes. BodyReturnedComplete describes text included in this result. Preview misses are inconclusive. Live full-text searches can report `unavailableBodies`.
