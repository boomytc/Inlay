"""Cold release builds, using the real desktop and terminal benchmarks. No publication."""
import argparse
import json
import os
from pathlib import Path
import re
from statistics import median
import subprocess
import tempfile
import time

# A second comparison isolates the effect of codegen-units from the LTO change.
profiles = {"fat1": ("fat", 1), "thin1": ("thin", 1), "thin4": ("thin", 4)}


def measure(name, directory):
    lto, units = profiles[name]
    env = dict(os.environ, CARGO_TARGET_DIR=str(directory),
               CARGO_PROFILE_RELEASE_LTO=lto, CARGO_PROFILE_RELEASE_CODEGEN_UNITS=str(units))
    start = time.monotonic()
    subprocess.run(["cargo", "build", "--release", "--locked", "-p", "inlay", "-p", "inlay-pty"],
                   env=env, check=True, timeout=2400)
    seconds = time.monotonic() - start
    exe = directory / "release" / ("inlay.exe" if os.name == "nt" else "inlay")
    sample = directory / "large.rs"
    sample.write_text("pub fn sample() -> u64 { 123456789 }\n" * 65000, encoding="utf-8")
    home = directory / "profile"
    home.mkdir()

    def run(mode, field):
        desktop = dict(env, HOME=str(home), USERPROFILE=str(home), APPDATA=str(home),
                       LOCALAPPDATA=str(home), XDG_CONFIG_HOME=str(home), XDG_CACHE_HOME=str(home),
                       INLAY_BENCH=mode)
        before = time.time_ns() / 1e6
        result = subprocess.check_output([str(exe), str(sample)], env=desktop, timeout=90, text=True)
        value = float(re.search(r"\b" + field + r"=([0-9.]+)", result)[1])
        return value - before if mode == "startup" else value

    startup = median(run("startup", "first_present_epoch_ms") for _ in range(5))
    scroll = run("scroll", "p95_ms")
    find = median(run("find:zqxjwv", "progress_ms") for _ in range(3))
    terminal = subprocess.check_output(
        ["cargo", "test", "--locked", "--release", "-p", "inlay-pty", "--test", "throughput",
         "--", "--exact", "throughput", "--ignored", "--nocapture"],
        env=env, timeout=900, encoding="utf-8")
    return dict(build_s=round(seconds, 3), bytes=exe.stat().st_size, startup_ms=round(startup, 2),
                scroll_p95_ms=scroll, find_ms=find, terminal_mbps=int(re.search(r"(\d+) MB/s", terminal)[1]))


def report(rows):
    medians = {key: {m: median(row[m] for row in rows[key]) for m in rows[key][0]} for key in rows}
    for name, sample in medians.items():
        base = medians["fat1"]
        if min(sample.values()) <= 0:
            raise ValueError("invalid measurement")
        within = (sample["build_s"] <= base["build_s"] * .90 and sample["bytes"] <= base["bytes"] * 1.05
                  and sample["terminal_mbps"] >= base["terminal_mbps"] * .97
                  and all(sample[m] <= base[m] * 1.03 for m in ["startup_ms", "scroll_p95_ms", "find_ms"]))
        print(name, sample, "within initial budgets:", within, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.rounds < 3:
        parser.error("run at least three rounds")
    rows = {key: [] for key in profiles}
    order = list(profiles)
    for i in range(args.rounds):
        for key in order:
            print("Round", i + 1, key, flush=True)
            with tempfile.TemporaryDirectory(prefix="inlay-profile-") as tmp:
                row = measure(key, Path(tmp))
            rows[key].append(row)
            args.output.write_text(json.dumps(rows, indent=2), encoding="utf-8")
            print(key, row, flush=True)
        order = order[1:] + order[:1]
    report(rows)
