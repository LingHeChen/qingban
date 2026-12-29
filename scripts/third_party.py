#!/usr/bin/env python3
"""Make a reproducible index and deduplicated copy of the packaged Rust notices."""
import argparse
import json
from pathlib import Path
import subprocess


def collect(media=False):
    host = next(s.split()[1] for s in subprocess.check_output(
        ["rustc", "-vV"], text=True).splitlines() if s.startswith("host:"))
    args = ["cargo", "metadata", "--locked", "--format-version=1", "--filter-platform", host]
    if media:
        args.extend(["--features", "media-ffmpeg"])
    packages = json.loads(subprocess.check_output(args))["packages"]
    lines = [
        "Third-party Rust dependencies, including build and test tools",
        "The terms in LICENSE apply only to Qingban's own work.",
        "Registry sources and their notices are available at the links below.",
        "See also the individual notices alongside this file.", "",
    ]
    texts = {}
    for pkg in sorted(packages, key=lambda p: (p["name"], p["version"])):
        if not pkg["source"]:
            continue
        name, version = pkg["name"], pkg["version"]
        root = Path(pkg["manifest_path"]).parent
        ids = []
        for file in sorted(root.iterdir()):
            if not file.name.lower().startswith(("license", "licence", "notice", "copyright", "copying", "third_party_notices")):
                continue
            if not file.is_file():
                continue
            content = file.read_text(encoding="utf-8", errors="replace").strip()
            if content:
                ids.append(str(texts.setdefault(content, len(texts) + 1)))
        lines += [f'{name} {version}   {pkg["license"] or pkg["license_file"]}',
                  f"https://crates.io/api/v1/crates/{name}/{version}/download"]
        if ids:
            lines.append("Notices " + ", ".join(ids))
        elif pkg["license"] == "MIT":
            lines.append("Authors " + ", ".join(a.split("<")[0].strip() for a in pkg["authors"]))
            lines.append("MIT terms reproduced in the accompanying notices.")
        lines.append("")
    for text, number in texts.items():
        lines.extend((f"===== Notice {number} =====", text, ""))
    # Keep the fixed file layout understood by existing updaters on both platforms.
    ucd = Path(__file__).resolve().parents[1] / "engine/assets/Unicode-UCD.txt"
    lines.extend(("===== Unicode Character Database =====", ucd.read_text(encoding="utf-8").strip(), ""))
    return "\n".join(lines)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("output", type=Path)
    parser.add_argument("--media", action="store_true")
    args = parser.parse_args()
    args.output.write_text(collect(args.media), encoding="utf-8")
