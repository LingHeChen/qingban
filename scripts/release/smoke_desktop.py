"""Launch an isolated real desktop and query only its built-in sample over MCP."""
import argparse
from pathlib import Path
import os
import subprocess
import sys
import tempfile
import time

CHECK = Path(__file__).resolve().parents[1] / "check_mcp.py"


def verify(exe):
    exe = exe.resolve(strict=True)
    subprocess.run([sys.executable, "-B", CHECK, "offline", "--binary", exe], check=True, timeout=60)
    with tempfile.TemporaryDirectory(prefix="qingban-smoke-") as home:
        profile = Path(home) / "测试配置"
        marker = profile / "mcp" / "enabled"
        marker.parent.mkdir(parents=True)
        marker.write_bytes(b"1")
        env = dict(os.environ, QINGBAN_GPUI_PROFILE=str(profile), QINGBAN_GPUI_SIZE="994x670",
                   PYTHONUTF8="1")
        with subprocess.Popen([exe, "--example", "csv"], cwd=home, env=env) as desktop:
            try:
                for _ in range(40):
                    time.sleep(0.75)
                    if desktop.poll() is not None:
                        raise SystemExit(f"Desktop exited at startup (exit {desktop.returncode})")
                    response = subprocess.run([sys.executable, "-B", CHECK, "list", "--binary", exe],
                                              env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                              text=True, encoding="utf-8", errors="replace", timeout=30)
                    if response.returncode == 0 and desktop.poll() is None:
                        print(response.stdout.strip())
                        print("Desktop opened the bundled workbook. Live local MCP passed.")
                        break
                else:
                    print(response.stdout[-1200:])
                    raise SystemExit("Desktop did not expose its sample workbook")
            finally:
                if desktop.poll() is None:
                    desktop.terminate()
                    try:
                        desktop.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        desktop.kill()
                        desktop.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    verify(parser.parse_args().binary)
