"""Verify the ZIP and the full installation lifecycle on a fresh hosted Windows VM."""
import ctypes
import os
from pathlib import Path
import subprocess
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


def files(root):
    return {name: pkg.checksum(root / name) for name in sorted(win.FILES)}


def main():
    pkg.check(os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted" and
              os.environ.get("GITHUB_ACTIONS") == "true", "Use only a fresh hosted Windows runner")
    ctypes.windll.kernel32.SetErrorMode(0x0001 | 0x0002)
    win.verify(pkg.DIST)
    portable, setup = (pkg.DIST / name for name in win.names())
    installed = Path(os.environ["LOCALAPPDATA"]) / "Programs/QingbanDesktop"
    link = Path(os.environ["APPDATA"]) / r"Microsoft\Windows\Start Menu\Programs\轻办\轻办.lnk"
    pkg.check(not installed.exists() and not registry() and not link.exists(), "Existing installation")
    with tempfile.TemporaryDirectory(prefix="Qingban-test-") as tmp:
        dest = Path(tmp) / "免安装 版"
        with ZipFile(portable) as z:
            z.extractall(dest)
        app = dest / "Qingban"
        hashes = files(app)
        smoke_desktop.verify(app / "Qingban.exe")
        pkg.check(files(app) == hashes, "Portable files changed after launch")
        print("Verified ZIP launch from a Unicode path", flush=True)

        for action in ("Install", "Reinstall"):
            subprocess.run([setup, "/S"], check=True, timeout=180)
            pkg.check(link.is_file() and registry() == {
                "DisplayName": "轻办", "DisplayVersion": pkg.version(),
                "InstallLocation": str(installed),
                "UninstallString": '"' + str(installed / "Uninstall.exe") + '"',
            }, f"{action} metadata mismatch")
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
        pkg.check(guard.read_text(encoding="utf-8") == "preserve", "User data lost on uninstall")
        print("Verified uninstall and preservation of user files")


if __name__ == "__main__":
    main()
