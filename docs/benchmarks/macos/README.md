# macOS desktop capture benchmark

On this Mac, Recho used 51% less physical memory on average and 62% less CPU time than Whistle during capture. Whistle had shorter round trips across all four workloads. Both clients forwarded all 64,800 requests with byte-identical responses, including 1,800 requests of at least 1 MiB. Each transferred 9.86 GiB of application data in each direction.

[Raw measurements](data/) · [Traffic generator and sampler](run.py) · [Reproduction](#reproduction)

![Mean and peak memory footprint and CPU, plus p95 round trips for 1, 5 and 10 MiB requests](comparison.svg)

## Three-hour results

| Metric | Recho | Whistle |
| --- | ---: | ---: |
| Mean physical footprint | 297.5 MiB | 607.5 MiB |
| Peak sampled footprint | 862.1 MiB | 1,237.2 MiB |
| Mean CPU, one core = 100% | 2.05% | 5.42% |
| Highest five-second CPU | 3.67% | 9.13% |
| CPU time | 220.9 s | 585.0 s |
| p50 / p95 / p99 round trip | 14.38 / 32.47 / 54.56 ms | 6.18 / 12.52 / 18.40 ms |
| Round trips over 100 ms | 41 | 0 |
| Verified responses | 64,800 / 64,800 | 64,800 / 64,800 |
| Mean scheduled requests per second | 6.0 | 6.0 |
| Profile allocation growth under load | 0.0 MiB | 1,245.4 MiB |
| Process disk writes under load | 0.0 MiB | 2,296.5 MiB |

The workload sets the request rate, averaging 6 requests per second over three hours. Both apps kept up with the schedule. The 36,000 requests in the burst phase account for 56% of the overall latency distribution. Of Recho's 41 round trips above 100 ms, 34 occurred during bursts.

![Minute-by-minute resource use across all three hours and both idle periods](usage.svg)

Recho reached its highest footprint 18 minutes and 20 seconds into the first hour. The next two hours peaked at 382.3 and 412.6 MiB. Whistle peaked near the transition from large requests to bursts in each hour. Five minutes after traffic stopped, Recho still occupied 396.9 MiB and Whistle occupied 451.5 MiB. One run per app cannot establish a long-term growth rate or a memory leak.

## By workload

The figures pool the same phase across three hours. Both clients ran the same sequence. The direct column comes from a separate five-minute run without a proxy.

| Phase | Requests per app | Mean MiB, Recho / Whistle | Mean CPU, Recho / Whistle | p95 direct | p95 Recho | p95 Whistle |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Routine | 9,000 | 171.6 / 484.9 | 2.81% / 5.27% | 2.49 ms | 10.63 ms | 4.32 ms |
| Large | 1,350 | 394.6 / 786.3 | 1.42% / 5.60% | 11.03 ms | 69.96 ms | 23.85 ms |
| Burst | 36,000 | 151.0 / 635.8 | 2.79% / 5.37% | 9.40 ms | 33.41 ms | 13.01 ms |
| Mixed | 18,450 | 348.2 / 537.9 | 1.82% / 5.39% | 3.12 ms | 11.72 ms | 5.10 ms |

### Large-request round trips

Each size has 450 observations per proxy and 20 direct observations in the large-request phase. The same number of bytes travel back in the response. Values are p50 / p95 in milliseconds.

| Body size | Direct | Recho | Whistle |
| --- | ---: | ---: | ---: |
| 1 MiB | 2.31 / 6.69 | 9.79 / 20.34 | 4.69 / 8.42 |
| 5 MiB | 6.48 / 7.51 | 34.52 / 48.64 | 13.09 / 16.93 |
| 10 MiB | 10.43 / 11.35 | 57.40 / 79.92 | 21.02 / 26.09 |

## Environment

Whistle ran first, from 18:47 to 21:57 on December 31, 2026. Recho ran from 21:59 that evening to 01:09 on January 1, 2027. Times use UTC+8 and include five minutes of idle sampling before and after each three-hour load. Background activity and window occlusion were uncontrolled.

| Environment | Configuration |
| --- | --- |
| Computer | Apple M1 Max, 10 CPU cores, 32 GiB, AC power |
| OS | macOS 26.7.3 (25G342), arm64 |
| Recho | [v0.2.1](https://github.com/jyy2luck/recho/releases/tag/v0.2.1) · [source](https://github.com/jyy2luck/recho/commit/a07c9147491daf400e2a028fa0fbad00679d8cc6) |
| Whistle | [Whistle Client v1.6.17](https://github.com/avwo/whistle-client/releases/tag/v1.6.17) for Apple silicon |

The tested files and SHA-256 digests are listed below.

- [Recho universal ZIP](https://github.com/jyy2luck/recho/releases/download/v0.2.1/recho-macos-0.2.1.zip) · `a0a342432820c8d4df7451b283d5e8fd37e9ce10f663a11e5cb709ad5f5be1a1`
- [Whistle arm64 DMG](https://github.com/avwo/whistle-client/releases/download/v1.6.17/Whistle-v1.6.17-mac-arm64.dmg) · `143aeb9e1fe3682711c3b59335d81a2090d1573fd9e4352c7a752502d0ecb1c0`

**Capture settings affect this comparison.** Recho ran in isolated mode with in-memory capture, a 1,500-row live limit and a [256 MiB live body budget](https://github.com/jyy2luck/recho/blob/v0.2.1/engine/src/capture_persistence.rs#L15). Whistle used a fresh Electron profile with engine 2.10.16. Its [ordinary body limit](https://github.com/avwo/whistle/blob/v2.10.16/lib/inspectors/data.js) is 1 MiB per direction under the default non-streaming path. Most of the measured Whistle profile growth was in Electron's cache. Disk counters cover the sampled process tree and the temporary profile only. These results do not measure the cost of saving identical histories.

## Hourly results and direct reference

Each row covers one completed interval. Memory uses the mean and highest sampled physical footprint. CPU shows the mean share of one core. Latencies use nearest-rank percentiles of verified replies.

| Client | Interval | Verified / sent | Mean MiB | Peak MiB | CPU | p50 ms | p95 ms | p99 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Direct | routine | 300 / 300 | – | – | – | 0.97 | 2.49 | 4.62 |
| Direct | large | 60 / 60 | – | – | – | 6.73 | 11.03 | 12.16 |
| Direct | burst | 1,200 / 1,200 | – | – | – | 6.36 | 9.40 | 11.47 |
| Direct | mixed | 246 / 246 | – | – | – | 0.94 | 3.12 | 6.88 |
| Whistle | Idle | – | 287.3 | 337.2 | 1.53% | – | – | – |
| Whistle | Hour 1 | 21,600 / 21,600 | 600.6 | 1237.2 | 5.58% | 6.39 | 12.89 | 18.37 |
| Whistle | Hour 2 | 21,600 / 21,600 | 611.7 | 1200.1 | 5.36% | 6.10 | 12.43 | 19.07 |
| Whistle | Hour 3 | 21,600 / 21,600 | 610.1 | 1171.8 | 5.30% | 6.09 | 12.17 | 17.71 |
| Whistle | Recovery | – | 450.1 | 455.0 | 1.26% | – | – | – |
| Recho | Idle | – | 55.0 | 55.4 | 0.18% | – | – | – |
| Recho | Hour 1 | 21,600 / 21,600 | 293.6 | 862.1 | 1.95% | 14.61 | 33.41 | 51.43 |
| Recho | Hour 2 | 21,600 / 21,600 | 284.8 | 382.3 | 2.09% | 14.47 | 31.64 | 54.91 |
| Recho | Hour 3 | 21,600 / 21,600 | 314.1 | 412.6 | 2.10% | 14.10 | 32.09 | 57.06 |
| Recho | Recovery | – | 396.9 | 396.9 | 0.35% | – | – | – |

[Raw CSV data](data/) · [Test driver](run.py)

## Schedule

Both desktop apps run with fresh profiles, one at a time. A local HTTP/1.1 client sends POST requests through the active proxy to a loopback echo server. Each response must return HTTP 200 and match the request body byte for byte. All sizes refer to one direction. The system proxy stays off.

Each hour repeats this schedule without restarting the app or clearing the capture list.

| Minutes | Workload | Requests per hour |
| --- | --- | ---: |
| 0–10 | 5 requests/s, 8 KiB each | 3,000 |
| 10–25 | One request every 2 s, cycling through 1, 5 and 10 MiB | 450 |
| 25–35 | One burst of 20 concurrent 8 KiB requests each second | 12,000 |
| 35–60 | 4 requests/s at 8 KiB and one rotating large request every 10 s | 6,150 |
| Total | 64,800 scheduled requests per client over three hours | 21,600 |

## Reading the data

The CSV files contain numeric measurements and synthetic workload labels. The origin logs count unique missing paths independently of the response checks. The app names identify the resource traces, and numbered files contain individual requests for each hour. Every sample included one process for Recho or six for Whistle. Separate 149-request probes verified capture before the timed runs. The success count measures end-to-end delivery. We did not count every retained capture row.

Both traces have 2,281 samples including time zero. Use `300 < elapsed_s <= 11100` for the 2,160 five-second intervals under load. Each interval uses its ending memory sample. The chart averages 12 samples per minute. Peak values in tables use the original five-second samples. All sample timestamps were within 96 ms of schedule. Request launch lag at p99 was 16.75 ms for Recho and 16.45 ms for Whistle. The maximum lag stayed below 78 ms for both.

Every five seconds the sampler sums the macOS physical memory footprint of the desktop process and its descendants. CPU usage is the change in process CPU time divided by wall time. One fully occupied core is 100%. The traffic generator and echo server are excluded. Short spikes can fall between samples.

This is a fixed-rate HTTP workload on one Mac. Forwarding a request does not guarantee the app retained a complete copy for inspection. Record limits, body limits and persistence policies can differ. TLS, WAN conditions and maximum throughput are outside the test.

## Reproduction

This run uses Python 3.13.5 and the standard library. Start the desktop app with an empty temporary profile. Use Recho's `--isolated` option and a dedicated `TMPDIR`. For Whistle Client 1.6.17 (engine 2.10.16), set `WHISTLE_PATH`, `HOME`, `CFFIXED_USER_HOME`, `TMPDIR` and `--user-data-dir` to private paths. Set the Whistle listener to 127.0.0.1 and leave system proxy integration off. Keep the capture window open. The app's PID is the main desktop process, which can differ from the process listening on the proxy port.

Run [the sampler and echo driver](run.py) from a new output directory. Supply the root of the temporary profile for disk measurements. Use a new profile after any short `--probe` run. Quit one client before starting the next.

```sh
python3 "$SCRIPT" direct
caffeinate -di python3 "$SCRIPT" whistle --pid "$WHISTLE_PID" --port "$WHISTLE_PORT" --profile "$WHISTLE_PROFILE"
caffeinate -di python3 "$SCRIPT" recho --pid "$RECHO_PID" --port "$RECHO_PORT" --profile "$RECHO_PROFILE"
```

Each request uses a fresh TCP connection. The generator schedules one second of requests at a time and waits for that batch to finish before starting the next. `lag_ms` measures lateness against the schedule. `rtt_ms` measures elapsed time from the HTTP call through reading the complete response. The direct reference uses 60, 120, 60 and 60 seconds for the four phases. Its mix differs, so compare by phase and payload.

Physical footprint and RSS come from `proc_pid_rusage`. RSS may count shared pages multiple times. CPU and disk I/O counters use deltas for processes present at both ends of a five-second interval. This can miss activity by short-lived helpers. Profile allocation is sampled once a minute with `du -sk`.
