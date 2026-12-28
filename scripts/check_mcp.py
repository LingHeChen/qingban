#!/usr/bin/env python3
"""Probe an isolated copy of Qingban through its real local stdio transport.

Uses only built-in examples. Never prints grant handles, paths or cell contents.
The "offline" case can also be run against a freshly extracted app without a GUI.
"""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import subprocess
import tempfile

from release.package import bundle_path

BIN = bundle_path() / "Contents" / "MacOS" / "Qingban"
EXPECTED = {
    "list_workbooks", "request_access", "read_selection", "inspect_workbook",
    "run_analysis", "release_access", "analysis_help",
    "create_chart", "list_chart_targets", "insert_chart",
}
COLORS = ["蓝色", "橙色"]


@contextmanager
def session(binary, profile, discover=False):
    env = dict(os.environ, QINGBAN_GPUI_PROFILE=str(profile))
    with subprocess.Popen([binary, "--mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, encoding="utf-8", env=env) as proc:
        seq = 0

        meta = {}

        def rpc(method, *, error=None, **params):
            nonlocal seq
            seq += 1
            if meta:
                params.setdefault("_meta", meta)
            json.dump(dict(jsonrpc="2.0", id=seq, method=method, params=params), proc.stdin)
            proc.stdin.write("\n")
            proc.stdin.flush()
            reply = json.loads(proc.stdout.readline())
            assert reply["jsonrpc"] == "2.0" and reply["id"] == seq, method
            if error is not None:
                assert reply["error"]["code"] == error, method
                return
            assert "result" in reply, method
            if discover:
                result = reply["result"]
                assert result["resultType"] == "complete"
                assert result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"] == "qingban"
            return reply["result"]

        def tool(name, fail=False, **arguments):
            res = rpc("tools/call", name=name, arguments=arguments)
            if fail:
                assert res.get("isError"), f"{name} 必须拒绝"
                return
            if res.get("isError"):
                raise RuntimeError(name + " · " + res["content"][0]["text"][:160])
            return res["structuredContent"]

        try:
            identity = {"name": "轻办本机验证", "version": "1"}
            if discover:
                info = rpc("server/discover")
                key = "io.modelcontextprotocol/protocolVersion"
                meta[key] = info["supportedVersions"][0]
                meta["io.modelcontextprotocol/clientInfo"] = identity
                rpc("tools/list", _meta={key: "unsupported"}, error=-32022)
                for arg in ({"scope": "full_control"}, {"full": True}, {"path": "未打开.xlsx"}):
                    rpc("tools/call", name="request_access", arguments=arg, error=-32602)
            else:
                info = rpc("initialize", protocolVersion="2025-11-25", capabilities={},
                           clientInfo=identity)
                assert info["serverInfo"]["name"] == "qingban"
                proc.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
            assert {v["name"] for v in rpc("tools/list")["tools"]} == EXPECTED
            language = tool("analysis_help")["language"]
            assert "Luau" in language and "64 KiB" in language
            yield tool
        finally:
            proc.stdin.close()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                raise
            assert proc.returncode == 0, "MCP 子进程异常退出"


def verify_offline(binary):
    with tempfile.TemporaryDirectory(prefix="qingban-mcp-") as profile:
        for discover in (False, True):
            with session(binary, profile, discover) as tool:
                result = tool("list_workbooks")
                assert not result["connected"] and result["workbooks"] == []
                tool("read_selection", True, grant_id="unauthorized")
                tool("request_access", True)
            assert not list(Path(profile).iterdir()), "发现工具不应写入桌面设置"
        print(f"独立配置未开启 MCP，初始化和发现均返回 {len(EXPECTED)} 项工具，越权参数被拒绝。")


def verify_edit(tool, gid):
    values = tool("read_selection", grant_id=gid)
    rows = values["rows"]
    assert len(rows) == 3 and all(len(r["values"]) == 3 for r in rows)
    assert rows[1]["values"][:2] == ["50", "24"], "请先把示例 B2 改成 50"
    assert values["formula_cells"] == 2
    assert values["visible_columns"] == ["B", "C", "D"]
    assert values["recalculated_formulas"] == 2
    assert values["cached_formulas"] == values["missing_formula_values"] == 0
    assert [r["values"][2] for r in rows[1:]] == ["1200", "768"]
    print("编辑后选区内两笔公式已重算，预算分别为 1200 和 768。")
    cols = tool("inspect_workbook", grant_id=gid, header=1)["reports"]["result"]["columns"]
    assert len(cols) == 3
    first = json.dumps(cols[0]["name"], ensure_ascii=False)
    amount = json.dumps(cols[2]["name"], ensure_ascii=False)
    query = ("return qb.read('s1',{header=1}):agg({n=count(),total=sum(" +
             first + "),amount=sum(" + amount + ")})")
    data = tool("run_analysis", grant_id=gid, script=query)
    result = data["reports"]["result"]["preview"][0]
    assert result["n"] == 2 and result["total"] == 82 and result["amount"] == 1968
    print("未保存的表格已参与计算，单价合计 82，预算合计 1968。")


def verify_reconciliation(tool, gid):
    for color in COLORS:
        rows = tool("read_selection", grant_id=gid, selection=color)["rows"]
        assert len(rows) == 7 and all(len(row["values"]) == 1 for row in rows)
    tool("read_selection", True, grant_id=gid, selection="紫色")
    tool("run_analysis", True, grant_id=gid, script="return qb.read('selection'):select('G')")
    script = ("return qb.read('selection'):calculate('差额','D','-','E')"
              ":filter(col('差额'):ne(0)):agg({n=count(),gap=sum('差额')})")
    data = tool("run_analysis", grant_id=gid, script=script, selections=COLORS)
    result = data["reports"]["result"]["preview"][0]
    assert result["n"] == 3 and result["gap"] == 170
    print("两色选区与桌面对账一致，3 笔差异合计 170。选区外读取被拒绝。")


def check(binary, mode):
    if mode == "offline":
        return verify_offline(binary)
    profile = os.environ.get("QINGBAN_GPUI_PROFILE")
    if not profile or not (Path(profile) / "mcp" / "enabled").is_file():
        raise SystemExit("请在隔离测试目录的轻办实例中开启 MCP")
    with session(binary, profile) as tool:
        books = tool("list_workbooks")["workbooks"]
        assert len(books) == 1, "请只打开一个示例工作簿"
        item = books[0]
        assert not item.get("path"), "请使用内置示例副本"
        assert item["name"] in {"报名对账明细.csv", "活动预算与支出.xlsx"}
        assert not item.get("access")
        selections = {a["address"]: a["color_name"] for a in item["selections"]}
        print(f"{len(EXPECTED)} 项工具，1 本示例工作簿，选区", selections, flush=True)
        tool("read_selection", True, grant_id="unauthorized")
        if mode == "list":
            return
        params = dict(workbook_id=item["workbook_id"], scope="selection")
        if mode == "csv":
            assert item["name"] == "报名对账明细.csv"
            assert selections.get("D2:D8") == "蓝色" and selections.get("E2:E8") == "橙色"
            params.update(selections=COLORS, reason="只比较示例中的蓝色应收和橙色实收。")
        else:
            assert item["name"] == "活动预算与支出.xlsx" and list(selections) == ["B1:D3"]
            params.update(reason="核对示例表格中的单价和预算，仅使用 B1:D3。")
        print("等待本地选区授权", flush=True)
        grant = tool("request_access", mode == "deny", **params)
        if mode == "deny":
            assert not tool("list_workbooks")["workbooks"][0].get("access")
            print("拒绝生效")
            return
        assert grant["mode"] == "explicit" and grant["scope"] == "selection"
        gid = grant["grant_id"]
        if mode == "csv":
            verify_reconciliation(tool, gid)
        else:
            verify_edit(tool, gid)
        if mode == "revoke":
            input("请在工作表中改变选区，然后按回车")
        else:
            assert not tool("release_access", grant_id=gid)["full_control"]
        tool("read_selection", True, grant_id=gid)
        assert not tool("list_workbooks")["workbooks"][0].get("access")
        print("授权已失效，旧授权再次读取被拒绝。")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("请勿关闭 Python 断言")
    parser = argparse.ArgumentParser()
    parser.add_argument("mode", choices=["offline", "list", "deny", "allow", "revoke", "csv"],
                        default="offline", nargs="?")
    parser.add_argument("--binary", type=Path, default=BIN)
    args = parser.parse_args()
    check(args.binary, args.mode)
