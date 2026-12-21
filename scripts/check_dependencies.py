#!/usr/bin/env python3
"""Check the entire lock file, active feature graph, and headless engine boundary."""
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]


def packages(*spec):
    tree = subprocess.check_output([
        "cargo", "tree", "--locked", "--all-features", "--prefix", "none",
        "--format", "{p}", "-e", "normal,build,dev", *spec
    ], cwd=ROOT, text=True)
    return {line.split()[0] for line in tree.splitlines() if " v" in line}


def check():
    # Include target-specific and optional packages, even when the current
    # machine does not have the sources for those targets in its Cargo cache.
    lock = (ROOT / "Cargo.lock").read_text()
    all_targets = set(re.findall(r'^\[\[package\]\]\nname = "([^"]+)"$', lock, re.M))
    active = packages("--workspace")
    engine = packages("-p", "qingban-engine")
    if not {"qingban-engine", "mlua", "luau0-src", "gpui"} <= active <= all_targets:
        raise SystemExit("依赖图缺失，或与 Cargo.lock 不一致")
    if {"lua-src", "luajit-src"} & all_targets or "luau0-src" not in engine:
        raise SystemExit("工作区和分析引擎需统一使用 Luau")
    old = {"eframe", "emath", "ecolor", "epaint", "epaint_default_fonts", "egui"}
    found = {p for p in all_targets | active if p in old or p.startswith(("egui-", "egui_"))}
    if found:
        raise SystemExit("检测到旧界面依赖 " + ", ".join(sorted(found)))
    if "qingban-engine" not in engine or {"gpui", "qingban-gpui"} & engine:
        raise SystemExit("文档引擎错误地引入了窗口层")
    print(f"依赖检查通过，锁文件 {len(all_targets)} 个包名，当前全功能图 {len(active)} 个，"
          f"无界面引擎 {len(engine)} 个，统一使用 Luau，均无 egui 依赖")


if __name__ == "__main__":
    check()
