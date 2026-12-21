#!/usr/bin/env python3
"""Compare the Lua 5.4 baseline and this Luau tree with the same Rust test."""
import argparse
import json
from pathlib import Path
import platform
import re
import shutil
import statistics
import subprocess
import tempfile

from check_large import ROOT, cargo_env

BASE = "d5b41c60500c618a0e1d34a60158ec7f929a1349"
CASES = ("first_snapshot", "reload_text", "no_change", "status", "toolbar",
         "menu_event_pair", "analysis_plan")


def baseline(tmp):
    # Use committed source, not the user's local main branch or another checkout.
    archive = tmp / "lua54.tar"
    folder = tmp / "lua54"
    folder.mkdir()
    subprocess.run(["git", "archive", "-o", str(archive), BASE], cwd=ROOT, check=True)
    subprocess.run(["tar", "-xf", str(archive), "-C", str(folder)], check=True)
    module = Path("src/editor/tests/runtime_bench.rs")
    shutil.copyfile(ROOT / module, folder / module)
    # The historic checkout still builds its original Lua workspace. Expose
    # the same text under the path used by the shared reload benchmark.
    shutil.copyfile(folder / "ui/workspace.lua", folder / "ui/workspace.luau")
    with (folder / "src/editor/tests.rs").open("a") as f:
        f.write("\nmod runtime_bench;\n")
    return folder


def build(folder, dest, offline):
    env = cargo_env()
    env.setdefault("CARGO_TARGET_DIR", str(ROOT / "target"))
    command = ["cargo", "test", "--locked", "--release", "--features", "dev-ui",
               "--no-run", "--message-format=json-render-diagnostics"]
    if offline:
        command.append("--offline")
    log = subprocess.check_output(command, cwd=folder, env=env, text=True)
    records = (json.loads(line) for line in log.splitlines())
    exe, = [a["executable"] for a in records if a.get("executable")
            and a["target"]["name"] == "qingban-gpui" and a["profile"]["test"]]
    # Cargo may reuse artifact paths. Keep both executables before timing either.
    shutil.copy2(exe, dest)
    return dest


def measure(exe, folder):
    env = dict(cargo_env(), QB_SCRIPT_BENCH="1")
    output = subprocess.check_output(
        [str(exe), "script_runtime", "--ignored", "--nocapture", "--test-threads=1"],
        cwd=folder, env=env, text=True, timeout=120)
    timings = {name: {"p50": int(median), "p95": int(p95)} for name, median, p95 in
               re.findall(r"QB_VM (\w+) (\d+) (\d+)", output)}
    if set(timings) != set(CASES):
        raise RuntimeError(f"工作区测试结果不完整\n{output}")
    return timings


def run(args, tmp):
    folders = {"lua54": baseline(tmp), "luau": ROOT}
    programs = {name: build(folder, tmp / (name + "-test"), args.offline)
                for name, folder in folders.items()}
    trials = {name: [] for name in programs}
    for i in range(args.repeat):
        # Alternate order to even out the effect of background activity.
        for name in (list(programs) if i % 2 == 0 else list(reversed(programs))):
            print(f"{i + 1}/{args.repeat}  {name}", flush=True)
            trials[name].append(measure(programs[name], folders[name]))
    print(f"{'case':20} {'Lua 5.4 (ns)':>14} {'Luau (ns)':>14} {'time change':>12}")
    results = {}
    for case in CASES:
        old, new = [statistics.median(t[case]["p50"] for t in trials[name]) for name in programs]
        change = new / old - 1
        results[case] = dict(lua54=old, luau=new, change=change)
        print(f"{case:20} {old:14,.1f} {new:14,.1f} {change:+11.1%}")
    if args.report:
        report = dict(baseline=BASE, machine=platform.machine(), units="ns",
                      rustc=subprocess.check_output(["rustc", "-V"], text=True).strip(),
                      median=results, trials=trials)
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--repeat", type=int, default=6)
    parser.add_argument("--report", type=Path)
    options = parser.parse_args()
    if options.repeat < 1:
        parser.error("--repeat must be positive")
    with tempfile.TemporaryDirectory(prefix="qingban-vm-") as temp:
        run(options, Path(temp))
