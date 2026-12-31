# Compare test sessions

- Preserve the user's baseline on the left and candidate on the right. Pass the two session UUIDs as `leftSessionId` and `rightSessionId` to `compare_test_sessions`. Use `hostMappings` only for known equivalent hosts. Report mapping and time-window differences.
- Inspect `groups` and page with `limit` and `offset`. Separate missing endpoints from missing captures. Compare counts, HTTP statuses, completed sample counts and latency. Check for differences in cache, network and retries before attributing a regression.
- For repeated requests, pair by a stable, non-sensitive identifier when available. For example, use `{"pairBy":"/orderId","pairSide":"request"}`. The default side is response. Keep ambiguous rows unpaired. Flag truncated lists.
- For a specific pair, use `compare_capture_fields` with both session IDs, `leftRecordId` and `rightRecordId` from the respective sides, and the intended `phase`. Report field paths, presence, types, header names and `partial` status. Page through changes. Only extract values when necessary, using `test_session_records` separately within each session.
