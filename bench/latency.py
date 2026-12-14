#!/usr/bin/env python3
"""Measure time from a synthetic file create to the matching WatchWiz JSON line."""

import argparse
import datetime
import json
import math
import platform
import queue
import random
import statistics
import subprocess
import tempfile
import threading
import time
from pathlib import Path


def read_lines(pipe, messages):
    with pipe:
        for line in pipe:
            messages.put(line)
    messages.put(None)


def next_line(messages):
    try:
        line = messages.get(timeout=8)
    except queue.Empty:
        raise RuntimeError("watcher did not emit a line within 8 seconds") from None
    if line is None:
        raise RuntimeError("watcher closed its output prematurely")
    return line


def measure(binary, mode, samples, entries, poll_ms):
    with tempfile.TemporaryDirectory(prefix="watchwiz-bench-") as directory:
        root = Path(directory)
        for index in range(entries):
            (root / f"fixture-{index}.txt").write_bytes(b"synthetic fixture\n")

        args = [
            str(binary), "--json", "--kind", "create", "--include", "watchwiz-probe-*.txt",
            "--max-events", str(samples), "--timeout-ms", str(max(samples * 1_000, 10_000)),
        ]
        if mode == "polling":
            args.extend(["--poll", "--poll-interval-ms", str(poll_ms)])
        args.append(str(root))

        with subprocess.Popen(
            args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            encoding="utf-8",
        ) as process:
            stdout = queue.Queue()
            stderr = queue.Queue()
            for pipe, messages in [(process.stdout, stdout), (process.stderr, stderr)]:
                threading.Thread(target=read_lines, args=(pipe, messages), daemon=True).start()
            try:
                ready = next_line(stderr).strip()
                if not ready.startswith("watchwiz: watching ") or not ready.endswith(f"({mode})"):
                    raise RuntimeError(f"expected {mode} readiness, got {ready!r}")

                jitter = random.Random(2026)
                observations = []
                for index in range(samples):
                    # Vary write phase relative to the polling timer.
                    time.sleep(jitter.uniform(0, poll_ms / 1_000))
                    target = root / f"watchwiz-probe-{index}.txt"
                    start = time.perf_counter_ns()
                    target.write_bytes(b"watchwiz latency probe\n")
                    line = next_line(stdout)
                    end = time.perf_counter_ns()
                    event = json.loads(line)
                    if event["kind"] != "create" or not any(
                        Path(path).name == target.name for path in event["paths"]
                    ):
                        raise RuntimeError(f"unexpected event for {target.name}: {line}")
                    observations.append(round((end - start) / 1_000_000, 3))
                    target.unlink()

                if process.wait(timeout=8) != 0:
                    raise RuntimeError(f"watcher failed: {next_line(stderr)}")
                ordered = sorted(observations)
                return {
                    "p50_ms": statistics.median(ordered),
                    "p95_ms": ordered[math.ceil(0.95 * len(ordered)) - 1],
                    "max_ms": max(ordered),
                    "observations_ms": observations,
                }
            finally:
                if process.poll() is None:
                    process.kill()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--samples", type=int, default=30)
    parser.add_argument("--entries", type=int, default=200)
    parser.add_argument("--poll-interval-ms", type=int, default=250)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.samples < 1 or args.entries < 0 or args.poll_interval_ms < 1:
        parser.error("samples and poll interval must be positive, and entries cannot be negative")

    binary = args.binary.resolve(strict=True)
    result = {
        "run_at_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
        "platform": platform.platform(),
        "cpu": platform.processor(),
        "python": platform.python_version(),
        "watchwiz": subprocess.check_output([str(binary), "--version"], text=True).strip(),
        "fixture_entries": args.entries,
        "samples_per_backend": args.samples,
        "poll_interval_ms": args.poll_interval_ms,
        "native": measure(binary, "native", args.samples, args.entries, args.poll_interval_ms),
        "polling": measure(binary, "polling", args.samples, args.entries, args.poll_interval_ms),
    }
    report = json.dumps(result, indent=2)
    if args.output:
        args.output.write_text(f"{report}\n", encoding="utf-8")
    print(report)


if __name__ == "__main__":
    main()
