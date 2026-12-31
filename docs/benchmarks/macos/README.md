# macOS desktop capture benchmark

Work in progress. Each client gets a separate three-hour run with a five-minute idle baseline and five minutes of recovery. The hourly checkpoints below will be published as they complete. Compare the clients only after both runs finish.

| Environment | Configuration |
| --- | --- |
| Computer | Apple M1 Max, 10 CPU cores, 32 GiB, AC power |
| OS | macOS 26.7.3 (25G342), arm64 |
| Recho | [v0.2.1](https://github.com/jyy2luck/recho/releases/tag/v0.2.1) · [source](https://github.com/jyy2luck/recho/commit/a07c9147491daf400e2a028fa0fbad00679d8cc6) |
| Whistle | [Whistle Client v1.6.17](https://github.com/avwo/whistle-client/releases/tag/v1.6.17) for Apple silicon |

## Checkpoints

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
