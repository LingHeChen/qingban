#!/usr/bin/env python3
"""Interleave both builds on identical fresh ledgers after compilation finishes."""
import argparse
import json
from pathlib import Path
import platform
import statistics
import subprocess
import tempfile

from check_large import ROOT, cargo_env, check


def environment(profile, media):
    # Source exactly the same flags and library paths as the bundle scripts.
    env = dict(cargo_env(), QB_BUILD_PROFILE=profile)
    init = "set -e\n" + ("source scripts/media-env.sh\n" if media else "")
    init += """source scripts/release-env.sh
python3 -c 'import json, os
print(json.dumps({k: v for k, v in os.environ.items() if k.startswith("QB_") or k in ("PATH", "CARGO_ENCODED_RUSTFLAGS", "LUAU_CXXFLAGS")}))'"""
    env.update(json.loads(subprocess.check_output(["/bin/bash", "-c", init], cwd=ROOT, env=env)))
    return env


def build(profile, args):
    env = environment(profile, args.media)
    common = ["--locked", "--profile", profile, "--message-format=json-render-diagnostics"]
    if args.offline:
        common += ["--offline"]
    if args.media:
        common += ["--features", "media-ffmpeg"]

    def cargo(*params):
        out = subprocess.check_output(["cargo", *params, *common], cwd=ROOT, env=env, text=True)
        artifacts = [json.loads(line) for line in out.splitlines()]
        exe, = [Path(a["executable"]) for a in artifacts if a.get("executable")
                and a.get("target", {}).get("name", "").replace("_", "-") == "qingban-gpui"]
        return exe

    return cargo("build"), cargo("test", "--no-run")


def run(args):
    builds = {p: build(p, args) for p in ("release", "compact")}
    summary = dict(rows=args.rows, media=args.media, cpu=platform.machine(),
                   rustc=subprocess.check_output(["rustc", "-V"], text=True).strip(),
                   order=[], results={})
    for name, (exe, _) in builds.items():
        summary["results"][name] = dict(before_bundle_bytes=exe.stat().st_size, trials=[])
    for trial in range(args.repeat):
        order = list(builds)
        if trial % 2:
            order.reverse()
        for profile in order:
            print(f"\n{profile}  {trial + 1} / {args.repeat}", flush=True)
            summary["order"].append(profile)
            exe, runner = builds[profile]
            job = argparse.Namespace(binary=exe, runner=runner, rows=args.rows, media=args.media,
                                     report=None, engine=False)
            with tempfile.TemporaryDirectory(prefix="qingban-profile-") as tmp:
                metrics = check(Path(tmp), job)
            fields = {k: v for k, v in metrics["layout"].items() if k.endswith("_ms")}
            results = metrics["results"]
            # The headless desktop loop is paced at 60 Hz. Separate the time
            # spent inside the engine from scheduling and IPC in the roundtrip.
            first, cached = results[0], results[-1]
            fields.update(total_rpc_ms=first["rpc_ms"], total_engine_ms=first["engine_ms"],
                          total_load_ms=first["load_ms"], cached_rpc_ms=cached["rpc_ms"],
                          cached_engine_ms=cached["engine_ms"],
                          all_rpc_ms=round(sum(q["rpc_ms"] for q in results), 3),
                          all_engine_ms=round(sum(q["engine_ms"] for q in results), 3),
                          frame_p95_ms=metrics["frame_p95_ms"])
            summary["results"][profile]["trials"].append(fields)
    for name, group in summary["results"].items():
        runs = group["trials"]
        group["median"] = {k: round(statistics.median(r[k] for r in runs), 4) for k in runs[0]}
        print(name, group["before_bundle_bytes"], group["median"])
    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--media", action="store_true")
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--repeat", type=int, default=3)
    parser.add_argument("--rows", type=int, default=300000)
    parser.add_argument("--report", type=Path, default=ROOT / "var" / "comparison.json")
    opts = parser.parse_args()
    if opts.repeat < 1 or not 50000 <= opts.rows <= 1048575:
        parser.error("至少重复 1 次，订单行数为 50000 到 1048575")
    run(opts)
