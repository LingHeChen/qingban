#!/usr/bin/env python3
"""Check the entire lock file, active feature graph, and headless engine boundary."""
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]


def check_scripts(lock):
    versions = re.findall(r'^name = "qingban-(?:gpui|engine)"\nversion = "([^"]+)"$', lock, re.M)
    if len(versions) != 2 or len(set(versions)) != 1:
        raise SystemExit("桌面版与文档引擎需使用同一个发布版本")
    source = re.findall(r'^name = "luau0-src"\nversion = "[^"]+\+luau(\d+)"$', lock, re.M)
    workflow = (ROOT / ".github/workflows/luau.yml").read_text()
    analyzer = re.findall(r'luau/releases/download/0\.(\d+)/luau-ubuntu.zip', workflow)
    if len(source) != 1 or source != analyzer:
        raise SystemExit("Luau 编译器和 CI 分析器版本不一致")
    for folder in ("ui", "src", "engine/src", "engine/examples"):
        for file in (ROOT / folder).rglob("*"):
            if file.suffix.lower() in {".lua", ".luac", ".luauc"}:
                raise SystemExit(f"请提交 Luau 源码，检测到旧脚本或字节码 {file.relative_to(ROOT)}")
            if file.suffix == ".luau" and not file.read_text().startswith("--!strict\n"):
                raise SystemExit(f"请为 Luau 脚本启用严格检查 {file.relative_to(ROOT)}")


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
    check_scripts(lock)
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
