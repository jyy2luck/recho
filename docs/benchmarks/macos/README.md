# macOS desktop capture benchmark

Work in progress. Each client gets a separate three-hour run with a five-minute idle baseline and five minutes of recovery. The hourly checkpoints below will be published as they complete. Compare the clients only after both runs finish.

| Environment | Configuration |
| --- | --- |
| Computer | Apple M1 Max, 10 CPU cores, 32 GiB, AC power |
| OS | macOS 26.7.3 (25G342), arm64 |
| Recho | [v0.2.1](https://github.com/jyy2luck/recho/releases/tag/v0.2.1) · [source](https://github.com/jyy2luck/recho/commit/16f7c5cdbaae6a4c880ecdb7e57c5dc759b13b41) |
| Whistle | [Whistle Client v1.6.17](https://github.com/avwo/whistle-client/releases/tag/v1.6.17) for Apple silicon |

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
