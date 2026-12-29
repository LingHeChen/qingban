"""Verify the ZIP and the full installation lifecycle on a fresh hosted Windows VM."""
import ctypes
import os
from pathlib import Path
import subprocess
import shutil
import tempfile
import time
import winreg
from zipfile import ZipFile

import package as pkg
import smoke_desktop
import windows_package as win

KEY = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\QingbanDesktop"


def registry():
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, KEY, 0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as key:
            return {value: winreg.QueryValueEx(key, value)[0] for value in
                    ("DisplayName", "DisplayVersion", "InstallLocation", "UninstallString")}
    except FileNotFoundError:
        return {}


EXTENSIONS = ("docx", "doc", "xlsx", "xls", "csv", "pptx", "ppt", "pdf", "md")
CAPABILITIES = r"Software\QingbanDesktop\Capabilities"


def user_value(path, name):
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, path, 0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as key:
            return winreg.QueryValueEx(key, name)[0]
    except FileNotFoundError:
        return None


def defaults():
    base = r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts"
    return [(user_value(fr"{base}\.{ext}\UserChoice", "ProgId"),
             user_value(fr"Software\Classes\.{ext}", "")) for ext in EXTENSIONS]


def associations(installed, previous):
    pkg.check(defaults() == previous, "Changed the user's document defaults")
    registration = user_value(r"Software\RegisteredApplications", "轻办")
    pkg.check(registration == (CAPABILITIES if installed else None), "Default app registration mismatch")
    for ext in EXTENSIONS:
        name = "QingbanDesktop." + ext
        assoc = user_value(CAPABILITIES + r"\FileAssociations", "." + ext)
        command = user_value(fr"Software\Classes\{name}\shell\open\command", "")
        candidate = user_value(fr"Software\Classes\.{ext}\OpenWithProgids", name)
        expected = (name, f'"{installed / "Qingban.exe"}" "%1"', "") if installed else (None, None, None)
        pkg.check((assoc, command, candidate) == expected, f"Incorrect handler for .{ext}")


def files(root):
    return {name: pkg.checksum(root / name) for name in sorted(win.FILES)}


def restart_after_update(app, profile):
    # Exercise the real installed exe while it is mapped, including Unicode
    # paths, the startup acknowledgement and deferred removal of the backup.
    env = dict(os.environ, QINGBAN_GPUI_PROFILE=str(profile))
    exe = app / "Qingban.exe"
    work = app / ".qingban-gpui-update-0123456789abcdef"
    previous = work / "previous"
    previous.mkdir(parents=True)
    ticket = work / ("launch-" + pkg.version())
    ticket.touch(exist_ok=False)
    with subprocess.Popen([exe], cwd=app, env=env) as original:
        try:
            time.sleep(2)
            pkg.check(original.poll() is None, "Original process exited")
            exe.rename(previous / exe.name)
            shutil.copyfile(previous / exe.name, exe)
            env["QINGBAN_GPUI_UPDATE_SESSION"] = work.name
            with subprocess.Popen([exe, "--relaunch-after-update"], cwd=app, env=env) as newer:
                try:
                    for _ in range(120):
                        pkg.check(newer.poll() is None, "Restarted process exited")
                        if (work / "ready").is_file():
                            break
                        time.sleep(0.25)
                    pkg.check(not ticket.exists() and (work / "ready").is_file(), "No restart acknowledgement")
                    (work / "ready").rename(work / "committed")
                    original.terminate()
                    original.wait(timeout=15)
                    for _ in range(60):
                        if not work.exists():
                            break
                        time.sleep(0.25)
                    pkg.check(not work.exists() and newer.poll() is None, "Update cleanup failed")
                    print("Verified mapped exe replacement, GPUI restart acknowledgement and cleanup", flush=True)
                finally:
                    if newer.poll() is None:
                        newer.kill()
        finally:
            if original.poll() is None:
                original.kill()


def main():
    pkg.check(os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted" and
              os.environ.get("GITHUB_ACTIONS") == "true", "Use only a fresh hosted Windows runner")
    ctypes.windll.kernel32.SetErrorMode(0x0001 | 0x0002)
    win.verify(pkg.DIST)
    portable, setup = (pkg.DIST / name for name in win.names())
    installed = Path(os.environ["LOCALAPPDATA"]) / "Programs/QingbanDesktop"
    link = Path(os.environ["APPDATA"]) / r"Microsoft\Windows\Start Menu\Programs\轻办\轻办.lnk"
    pkg.check(not installed.exists() and not registry() and not link.exists(), "Existing installation")
    previous = defaults()
    associations(None, previous)
    with tempfile.TemporaryDirectory(prefix="Qingban-test-") as tmp:
        dest = Path(tmp) / "免安装 版"
        with ZipFile(portable) as z:
            z.extractall(dest)
        app = dest / "Qingban"
        hashes = files(app)
        smoke_desktop.verify(app / "Qingban.exe")
        restart_after_update(app, Path(tmp) / "更新测试")
        pkg.check(files(app) == hashes, "Portable files changed after launch")
        print("Verified ZIP launch from a Unicode path", flush=True)

        associations(None, previous)
        for action in ("Install", "Reinstall"):
            subprocess.run([setup, "/S"], check=True, timeout=180)
            pkg.check(link.is_file() and registry() == {
                "DisplayName": "轻办", "DisplayVersion": pkg.version(),
                "InstallLocation": str(installed),
                "UninstallString": '"' + str(installed / "Uninstall.exe") + '"',
            }, f"{action} metadata mismatch")
            associations(installed, previous)
            pkg.check(files(installed) == hashes, "Setup and ZIP payloads differ")
            print(action + " passed. Checked every installed file and the Start menu link.", flush=True)

        smoke_desktop.verify(installed / "Qingban.exe")
        guard = installed / "User document.txt"
        guard.write_text("preserve", encoding="utf-8")
        subprocess.run([installed / "Uninstall.exe", "/S"], check=True, timeout=120)
        for _ in range(120):
            if not registry() and not link.exists() and win.payload(installed) == {guard.name}:
                break
            time.sleep(0.5)
        else:
            raise SystemExit("Uninstall left application files, registry entries or the shortcut")
        associations(None, previous)
        pkg.check(guard.read_text(encoding="utf-8") == "preserve", "User data lost on uninstall")
        print("Verified uninstall and preservation of user files")


if __name__ == "__main__":
    main()
