"""macOS HTTP echo benchmark. Run in an empty results directory, once per client."""
import argparse
import csv
import ctypes
import http.client
import random
import subprocess
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

MIB = 1024**2
SMALL = 8192
LARGE = (MIB, 5 * MIB, 10 * MIB)
HOST = "127.0.0.1"
PHASES = ("routine", "large", "burst", "mixed")
FULL = (600, 900, 600, 1500)
DIRECT = (60, 120, 60, 60)
PROBE = (5, 6, 5, 5)


def schedule(durations):
    for phase, duration in zip(PHASES, durations):
        for second in range(duration):
            if phase == "routine":
                batch = [(i / 5, SMALL) for i in range(5)]
            elif phase == "large":
                batch = [] if second % 2 else [(0, LARGE[second // 2 % 3])]
            elif phase == "burst":
                batch = [(0, SMALL)] * 20
            else:
                batch = [(i / 4, SMALL) for i in range(4)]
                if second % 10 == 0:
                    batch.append((0.125, LARGE[second // 10 % 3]))
            yield phase, sorted(batch)


class Echo(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def do_POST(self):
        size = int(self.headers.get("Content-Length", "0"))
        if size not in (SMALL, *LARGE):
            return self.send_error(400)
        data = self.rfile.read(size)
        self.server.received.append(self.path)
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(data)


def post(origin, proxy, target, data, due):
    conn = http.client.HTTPConnection(HOST, proxy or origin, timeout=10)
    url = f"http://{HOST}:{origin}{target}" if proxy else target
    start = time.monotonic()
    try:
        conn.request("POST", url, body=data, headers={
            "Connection": "close", "Content-Type": "application/octet-stream"
        })
        response = conn.getresponse()
        body = response.read()
        elapsed = time.monotonic() - start
        result = "ok" if response.status == 200 and body == data else f"bad-{response.status}"
    except (OSError, http.client.HTTPException) as error:
        elapsed = time.monotonic() - start
        result = type(error).__name__
    finally:
        conn.close()
    return round((start - due) * 1000, 3), round(elapsed * 1000, 3), result


def wait_until(due):
    time.sleep(max(0, due - time.monotonic()))


def load(args, server, start, hour, durations, sampler):
    rng = random.Random(42)
    bodies = {n: rng.randbytes(n) for n in (SMALL, *LARGE)}
    origin = server.server_port
    first = len(server.received)
    targets = []
    with open(f"{args.client}-{hour}.csv", "x", buffering=1) as file, ThreadPoolExecutor(24) as pool:
        writer = csv.writer(file, lineterminator="\n")
        writer.writerow(["id", "phase", "bytes", "lag_ms", "rtt_ms", "result"])
        for second, (phase, batch) in enumerate(schedule(durations)):
            if sampler and sampler.done():
                sampler.result()
            pending = []
            for offset, size in batch:
                due = start + second + offset
                wait_until(due)
                number = len(targets) + 1
                path = f"/echo/{hour}/{number}"
                targets.append(path)
                task = pool.submit(post, origin, args.port, path, bodies[size], due)
                pending.append((number, size, task))
            for number, size, task in pending:
                writer.writerow([number, phase, size, *task.result()])
    received = server.received[first:]
    print(f"Hour {hour}: {len(targets)} sent, {len(received)} received at origin, "
          f"{len(set(targets) - set(received))} missing", flush=True)
    with open(f"{args.client}-origin.csv", "a") as log:
        if hour == 1:
            log.write("hour,sent,received,missing\n")
        log.write(f"{hour},{len(targets)},{len(received)},{len(set(targets) - set(received))}\n")
    if durations == FULL:
        assert len(targets) == 21600
    wait_until(start + sum(durations))


def processes(root):
    table = subprocess.check_output(["ps", "-axo", "pid=,ppid="], text=True)
    children = {}
    for line in table.splitlines():
        pid, parent = map(int, line.split())
        children.setdefault(parent, []).append(pid)
    pids = [root]
    for pid in pids:
        pids.extend(children.get(pid, []))
    return pids


def sample(args, start, total):
    lib = ctypes.CDLL("/usr/lib/libproc.dylib")
    ratio = (ctypes.c_uint32 * 2)()
    ctypes.CDLL("/usr/lib/libSystem.B.dylib").mach_timebase_info(ratio)
    seconds = ratio[0] / ratio[1] / 1e9
    prev = {}
    cpu = read = written = 0
    baseline = None
    with open(f"{args.client}.csv", "x", buffering=1) as file:
        writer = csv.writer(file, lineterminator="\n")
        writer.writerow(["elapsed_s", "actual_s", "processes", "footprint_mib", "rss_mib",
                         "cpu_pct", "cpu_s", "read_mib", "written_mib", "profile_mib"])
        for t in range(0, total + 1, 5):
            wait_until(start + t)
            current = {}
            rss = footprint = 0
            old_cpu = cpu
            # rusage_info_v2 begins with a 16-byte UUID, followed by uint64 fields.
            for pid in processes(args.pid):
                u = (ctypes.c_uint64 * 32)()
                if lib.proc_pid_rusage(pid, 2, ctypes.byref(u)) != 0:
                    if pid == args.pid:
                        raise RuntimeError("Cannot sample desktop process")
                    continue
                key = pid, u[10]
                current[key] = ticks, r, w = u[2] + u[3], u[18], u[19]
                if key in prev:
                    a, b, c = prev[key]
                    cpu += (ticks - a) * seconds
                    read += r - b
                    written += w - c
                rss += u[8]
                footprint += u[9]
            now = time.monotonic()
            pct = 100 * (cpu - old_cpu) / (now - baseline) if baseline else 0
            baseline, prev = now, current
            disk = ""
            if t % 60 == 0:
                usage = subprocess.run(["du", "-sk", args.profile.resolve()], capture_output=True, text=True)
                if usage.returncode == 0:
                    disk = round(int(usage.stdout.split()[0]) / 1024, 3)
            writer.writerow([t, round(now - start, 4), len(current), round(footprint / MIB, 3),
                             round(rss / MIB, 3), round(pct, 4), round(cpu, 6),
                             round(read / MIB, 4), round(written / MIB, 4), disk])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("client", choices=("whistle", "recho", "direct"))
    parser.add_argument("--pid", type=int)
    parser.add_argument("--port", type=int)
    parser.add_argument("--profile", type=Path)
    parser.add_argument("--probe", action="store_true")
    args = parser.parse_args()
    direct = args.client == "direct"
    if direct and (args.port or args.pid or args.profile):
        parser.error("Direct run takes no proxy arguments")
    if not direct and not (args.pid and args.pid > 1 and args.port and args.profile and args.profile.is_dir()):
        parser.error("Provide the desktop PID, proxy port and isolated profile directory")
    durations = PROBE if args.probe else DIRECT if direct else FULL
    hours = 1 if direct or args.probe else 3
    idle = 0 if direct else 5 if args.probe else 300
    total = idle * 2 + sum(durations) * hours
    ThreadingHTTPServer.request_queue_size = 64
    with ThreadingHTTPServer((HOST, 0), Echo) as server, ThreadPoolExecutor(1) as pool:
        server.received = []
        threading.Thread(target=server.serve_forever, daemon=True).start()
        start = time.monotonic() + 1
        print(time.strftime("%Y-%m-%d %H:%M:%S %z", time.localtime(time.time() + 1)),
              args.client, total, "seconds", flush=True)
        sampler = None if direct else pool.submit(sample, args, start, total)
        for h in range(hours):
            load(args, server, start + idle + h * sum(durations), h + 1, durations, sampler)
        if not direct:
            sampler.result()
        server.shutdown()


if __name__ == "__main__":
    main()
