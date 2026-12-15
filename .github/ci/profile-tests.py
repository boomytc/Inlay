"""Compare Cargo with both nextest partitions, including ignored and doc tests."""
from collections import Counter
import json
from pathlib import Path
import re
import sys


def cargo(text):
    tests = Counter()
    for name, status in re.findall(r"^test (.+?) \.\.\. (ok|ignored|FAILED)\b", text, re.M):
        if status == "FAILED":
            raise ValueError("Cargo failed: " + name)
        tests[(name.removesuffix(" - should panic"), status)] += 1
    return tests


def partition(text):
    rows = re.findall(r"^\s+(PASS|SKIP|LEAK)\s+\[([^\]]*)\] \([^)]+\) (\S+) (.+)$", text, re.M)
    names = Counter()
    passed = Counter()
    timings = []
    for status, duration, binary, name in rows:
        names[(binary, name)] += 1
        if status != "SKIP":
            passed[(binary, name)] += 1
            timings.append((float(duration.strip().removesuffix("s")), binary, name))
            if status == "LEAK":
                print("::warning::Open output handle:", binary, name)
    return names, passed, timings


def compare(baseline, docs, one, two):
    cases = cargo(baseline)
    names, left, first = partition(one)
    other, right, second = partition(two)
    if not names or names != other or (left & right) or left + right - names:
        raise ValueError("Expected two disjoint partitions of the same binaries")
    actual = cargo(docs)
    combined = left + right
    for key, count in names.items():
        ran = combined[key]
        if ran:
            actual[(key[1], "ok")] += ran
        if count > ran:
            actual[(key[1], "ignored")] += count - ran
    if actual != cases:
        raise ValueError(f"Missing {list((cases - actual).items())[:5]}, unexpected {list((actual - cases).items())[:5]}")
    print("Verified", sum(cases.values()), "tests including ignored and doc tests.")
    print("20 slowest tests (seconds)")
    for seconds, binary, name in sorted(first + second, reverse=True)[:20]:
        print(f"{seconds:7.3f} {binary} {name}")


def timings(html):
    # Cargo emits the phase table in its standalone HTML. Never execute the JS.
    raw = html.split("const UNIT_DATA = ", 1)[1]
    units, _ = json.JSONDecoder().raw_decode(raw)
    print("Cargo unit time and phase breakdown (seconds, includes overlapping work)")
    for unit in sorted(units, key=lambda u: u["duration"], reverse=True):
        if not unit["name"].startswith("inlay") and unit["name"] != "xtask":
            continue
        phases = [f"{name}={span['end'] - span['start']:.2f}" for name, span in (unit.get("sections") or [])]
        print(f"{unit['duration']:7.2f} {unit['name']}{unit['target']}", *phases)


if __name__ == "__main__":
    root = Path(sys.argv[1])
    timings((root / "cargo-timing.html").read_text())
    compare(*[(root / name).read_text() for name in ("cargo.log", "docs.log", "part-1.log", "part-2.log")])
