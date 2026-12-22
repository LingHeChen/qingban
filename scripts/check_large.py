#!/usr/bin/env python3
"""Generate a fresh order ledger. Compare the real --mcp child process to Python."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile

from release.package import bundle_path

ROOT = Path(__file__).resolve().parents[1]
BIN = bundle_path() / "Contents" / "MacOS" / "Qingban"
GENERATE = ROOT / "scripts" / "bench_analysis.py"


def cargo_env():
    # The macOS Python launcher injects these three defaults together. cc-rs
    # tracks CPATH too, so retaining it rebuilds the C and Rust engine twice.
    env = dict(os.environ)
    if env.get("SDKROOT", "").endswith("/Developer/SDKs/MacOSX.sdk"):
        env.pop("SDKROOT")
        for key, default in (("CPATH", "/usr/local/include"), ("LIBRARY_PATH", "/usr/local/lib")):
            if env.get(key) == default:
                env.pop(key)
    return env


def digest(rows):
    data = json.dumps({"result": rows}, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(data.encode("utf8")).hexdigest()


def check(tmp, args):
    data = runpy.run_path(str(GENERATE))
    book, plan = tmp / "订单.xlsx", tmp / "queries.json"
    groups = {case: {} for case in data["CASES"]}
    data["write_xlsx"](book, data["rows"](args.rows, groups), args.rows, False)
    tasks = [
        {"case": key, "script": data["SETUP"] + value,
         "expected": data["reference"](groups[key], key)}
        for key, value in data["CASES"].items()
    ]
    tasks.append(dict(tasks[0]))
    plan.write_text(json.dumps(tasks), encoding="utf8")
    env = cargo_env()
    for key in ("QINGBAN_GPUI_PROFILE", "QINGBAN_TEST_HEADER", "QINGBAN_BENCH_EDIT",
                "QINGBAN_TEST_NEW_FILE"):
        env.pop(key, None)
    env.update(QINGBAN_TEST_XLSX=str(book), QINGBAN_BENCH_PLAN=str(plan),
               QINGBAN_MCP_BINARY=str(args.binary.resolve(strict=True)))
    if args.media and (not args.runner or args.engine) and "QB_MEDIA_FIXTURES" not in env:
        raise SystemExit("--media 需要设置 QB_MEDIA_FIXTURES")
    if args.runner:
        # Only these two cases produce the measurements. Leave audio devices,
        # playback, and other compatibility checks to the full verification run.
        command = [str(args.runner.resolve(strict=True)), "large_sheet_native_layout", "desktop_mining"]
    else:
        command = ["cargo", "test", "--profile", args.profile, "--locked"]
        if args.offline:
            command += ["--offline"]
        if args.media:
            command += ["--features", "media-ffmpeg"]
        command += ["--"]
    command += ["--ignored", "--nocapture", "--test-threads=1"]
    run = subprocess.run(command, env=env, cwd=ROOT, stdout=subprocess.PIPE,
                         stderr=subprocess.STDOUT, text=True, timeout=600)
    metrics = layout = None
    for line in run.stdout.splitlines():
        if "QBM {" in line:
            metrics = json.loads(line.split("QBM ", 1)[1])
        elif "QBL {" in line:
            layout = json.loads(line.split("QBL ", 1)[1])
        else:
            print(line)
    run.check_returncode()
    if metrics is None or len(metrics["results"]) != len(tasks):
        raise RuntimeError("未收到完整的 MCP 计算结果")
    if layout is None or layout["last_row"] != args.rows + 1:
        raise RuntimeError("未能验证分页布局和最后一行")
    metrics["layout"] = layout
    cache = metrics["results"][-1]["cache"]
    if not cache["hit_columns"] or cache["miss_columns"]:
        raise RuntimeError("重复查询未复用完整列缓存")
    for task, result in zip(tasks, metrics["results"]):
        key = task["case"]
        rows = data["reference"](groups[key], key)
        if result["case"] != key or digest(rows) != result["sha256"]:
            raise AssertionError(f"独立复算不符 {key}")
        print(f"{key:8} {result['rows']:3} 行    RPC {result['rpc_ms']:8.2f} ms    与独立复算一致")
    print(f"{args.rows} 条订单，含重复查询，共核对 {len(tasks)} 份完整报表。")
    if args.engine:
        # The same fixture exercises the original headless round-trip tests.
        # Never use the user's chosen output path or modify the input file.
        if env.pop("QB_DEFAULT_REMAP", None) == "1":
            env.pop("CARGO_ENCODED_RUSTFLAGS", None)
        command = ["cargo", "test", "--release", "--locked", "-p", "qingban-engine",
                   "--features", "mcp,analysis,media-ffmpeg" if args.media else "mcp,analysis",
                   "--test", "compat", "--test", "clean"]
        if args.offline:
            command += ["--offline"]
        command += ["--", "--ignored", "--nocapture", "--test-threads=1"]
        subprocess.run(command, env=env, cwd=ROOT, timeout=600, check=True)
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(json.dumps(metrics, indent=2, ensure_ascii=False) + "\n",
                               encoding="utf8")
    return metrics


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, default=BIN)
    parser.add_argument("--runner", type=Path, help="用已编译的对应测试程序重复测量")
    parser.add_argument("--profile", default="release")
    parser.add_argument("--media", action="store_true")
    parser.add_argument("--engine", action="store_true", help="用同一文件运行原引擎的额外兼容性测试")
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--report", type=Path)
    parser.add_argument("--rows", type=int, default=300000)
    options = parser.parse_args()
    minimum = 50000 if options.runner and not options.engine else 300000
    if not minimum <= options.rows <= 1048575:
        parser.error(f"此组测试需要 {minimum} 至 1048575 行数据")
    with tempfile.TemporaryDirectory(prefix="qingban-gpui-") as temporary:
        check(Path(temporary), options)
