#!/usr/bin/env python3
"""Submit a trusted tag run's signed artifacts using an existing Apple profile.

No self-hosted Actions runner, long-lived agent or Apple credentials in GitHub
are required in relay mode. Nothing downloaded here is executed.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

import package as pkg
import windows_package as windows

REPO = "LingHeChen/qingban"


def api(endpoint):
    return json.loads(subprocess.check_output(["gh", "api", f"repos/{REPO}/{endpoint}"]))


def run_info(run_id, expected):
    run = api(f"actions/runs/{run_id}")
    pkg.check(run["path"] == ".github/workflows/release.yml"
              and run["repository"]["full_name"] == REPO
              and run["head_repository"]["full_name"] == REPO
              and run["event"] in ("push", "workflow_dispatch")
              and run["head_sha"] == expected and run["head_branch"] == "v" + pkg.version(),
              "执行记录与当前项目、提交或标签不一致")
    pkg.check(run["status"] != "completed" or run["conclusion"] == "success", run["html_url"])
    return run


def submit(file, profile):
    print(f"向 Apple 提交 {file.name}  SHA-256 {pkg.checksum(file)}", flush=True)
    result = subprocess.check_output([
        "xcrun", "notarytool", "submit", file, "--keychain-profile", profile,
        "--wait", "--no-progress", "--output-format", "json", "--timeout", "30m",
    ])
    response = json.loads(result)
    print(response["id"], response["status"], flush=True)
    pkg.check(response["status"] == "Accepted", "Apple 公证失败，请用 notarytool log 查看提交记录")


def relay(run_id, profile, expected):
    start = time.monotonic()
    submitted = set()
    while time.monotonic() - start < 3 * 3600:
        try:
            run = run_info(run_id, expected)
            if run["status"] == "completed":
                print(run["html_url"], run["conclusion"], flush=True)
                return run
            items = api(f"actions/runs/{run_id}/artifacts")["artifacts"]
        except subprocess.CalledProcessError:
            time.sleep(20)
            continue
        for stage in ("app", "dmg"):
            label = f"notary-{stage}-{run['run_attempt']}"
            if label in submitted or not any(a["name"] == label and not a["expired"] for a in items):
                continue
            with tempfile.TemporaryDirectory(prefix="qingban-notary-", suffix=".noindex") as tmp:
                folder = Path(tmp)
                pkg.run("gh", "run", "download", str(run_id), "-R", REPO, "-n", label, "-D", tmp)
                if stage == "app":
                    file = folder / "signed-app.zip"
                    app = folder / "payload" / pkg.APP
                    try:
                        pkg.run("ditto", "-x", "-k", file, app.parent)
                        pkg.verify_app(app)
                    finally:
                        pkg.unregister_test_app(app)
                else:
                    file = folder / pkg.filename()
                    pkg.verify_dmg(file)
                submit(file, profile)
                submitted.add(label)
        time.sleep(15 if len(submitted) < 2 else 30)
    raise SystemExit("等待发布超时，请检查 Actions 运行记录")


def download_release(run, destination):
    """Hand only the verified public bytes to a local distribution channel."""
    tag = run["head_branch"]
    pkg.check(api(f"commits/{tag}")["sha"] == run["head_sha"], "发布标签对应的提交已变化")
    release = api(f"releases/tags/{tag}")
    pkg.check(not release["draft"] and not release["prerelease"] and release["tag_name"] == tag,
              "需要对应标签的正式发布")
    filename = pkg.filename()
    names = (filename, *windows.names(), pkg.SOURCE)
    files = [name + suffix for name in names for suffix in ("", ".sha256")]
    published = {asset["name"]: asset["digest"] for asset in release["assets"]}
    pkg.check(set(published) == set(files), "正式发布应包含三个安装包、独立 FFmpeg 源码和四个校验文件")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination.parent) as tmp:
        work = Path(tmp) / "public"
        with ThreadPoolExecutor(max_workers=2) as pool:
            public_files = pool.submit(pkg.run, "gh", "release", "download", tag,
                                       "-R", REPO, "-D", work)
            built_files = pool.submit(pkg.run, "gh", "run", "download", str(run["id"]),
                                      "-R", REPO, "-n", f"delivery-{run['run_attempt']}",
                                      "-D", Path(tmp) / "built")
            public_files.result()
            built_files.result()
        for name in files:
            public = work / name
            built = Path(tmp) / "built" / name
            pkg.check(public.is_file() and not public.is_symlink() and built.is_file()
                      and not built.is_symlink() and pkg.checksum(public) == pkg.checksum(built)
                      and published[name] == "sha256:" + pkg.checksum(public),
                      f"公开文件与发布任务产物不同 {name}")
        windows.verify(work)
        pkg.check_source(work)
        image = work / filename
        digest = pkg.checksum(image)
        pkg.check((work / files[1]).read_text() == f"{digest}  {filename}\n", "DMG 校验值不符")
        pkg.verify_dmg(image)
        pkg.run("xcrun", "stapler", "validate", image)
        pkg.run("spctl", "--assess", "--type", "open", "--context", "context:primary-signature", "-vv", image)
        pkg.check(not destination.exists(), f"交付目录已存在 {destination}")
        work.rename(destination)
        for name in names:
            print(f"交付文件 {destination / name}  SHA-256 {pkg.checksum(destination / name)}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", default=os.environ.get("NOTARY_PROFILE"))
    parser.add_argument("--download", type=Path, help="发布成功后复核两个平台的公开文件并保存到新目录")
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--run", type=int, help="已开始的 GitHub Actions 运行编号")
    group.add_argument("--tag", action="store_true", help="发布当前 main 的 Cargo 版本")
    args = parser.parse_args()
    if args.download:
        args.download = args.download.absolute()
        pkg.check(not args.download.exists(), f"交付目录已存在 {args.download}")
    pkg.check(args.profile, "请设置 NOTARY_PROFILE 或指定 --profile")
    subprocess.run(["xcrun", "notarytool", "history", "--keychain-profile", args.profile,
                    "--output-format", "json"], check=True, stdout=subprocess.DEVNULL)
    os.chdir(pkg.ROOT)
    sha = pkg.output("git", "rev-parse", "HEAD")
    tag = "v" + pkg.version()
    if args.tag:
        pkg.check(not pkg.output("git", "status", "--porcelain"), "请先提交本次变更")
        pkg.check(pkg.output("git", "symbolic-ref", "--short", "HEAD") == "main"
                  and api("commits/main")["sha"] == sha, "请在与远端一致的 main 上发布")
        remote = pkg.output("git", "remote", "get-url", "--push", "origin")
        pkg.check(re.fullmatch(r"(?:git@github\.com:|https://github\.com/)" + re.escape(REPO)
                                + r"(?:\.git)?", remote), "origin 与发布仓库不一致")
        pkg.run("git", "tag", "-a", tag, "-m", f"轻办 {tag}", sha)
        pkg.run("git", "push", "origin", "refs/tags/" + tag)
        for _ in range(40):
            runs = api(f"actions/workflows/release.yml/runs?head_sha={sha}&event=push")["workflow_runs"]
            matched = [r["id"] for r in runs if r["head_branch"] == tag]
            if matched:
                args.run = max(matched)
                break
            time.sleep(5)
    pkg.check(args.run, "没有找到对应的发布任务，请在 Actions 页面核实")
    print(f"https://github.com/{REPO}/actions/runs/{args.run}", flush=True)
    completed = relay(args.run, args.profile, sha)
    if args.download:
        download_release(completed, args.download)


if __name__ == "__main__":
    main()
