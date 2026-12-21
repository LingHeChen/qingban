"""Synthetic order data shared by the ledger and export regression checks."""
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED, ZIP_STORED

ROOT = Path(__file__).resolve().parents[1] / "engine"
HEADER = ("order_id", "store_id", "status", "amount_cents", "day")
CASES = {
    "total": 'ok:agg({n=count(), cents=sum("amount_cents")})',
    "daily": 'ok:group_by("day"):agg({n=count(), cents=sum("amount_cents")}):sort("day")',
    "top": 'ok:group_by("store_id"):agg({n=count(), cents=sum("amount_cents")}):sort("cents","desc"):limit(10)',
    "stores": 't:group_by("store_id"):agg({n=count(), cents=sum("amount_cents")}):sort("cents","desc"):limit(10)',
    "unique": ('t:group_by("order_id"):agg({n=count(), cents=sum("amount_cents")})'
               ':agg({groups=count(), n=sum("n"), cents=sum("cents")})'),
}
SETUP = """local source: string = "data"
local t=qb.read(source, {types={amount_cents="int"}})
local ok=t:filter(col("status"):eq("ok"))
return """


def rows(n, groups):
    unique = groups["unique"][None] = {"groups": n, "n": n, "cents": 0}
    for i in range(n):
        store, day = (i * 8831) % 19997, i % 31 + 1
        status, amount = ("ok" if i % 5 == 0 else "pending"), (i * 127 + 3) % 90997
        unique["cents"] += amount
        for case, key in (("stores", store), ("total", None), ("daily", day), ("top", store)):
            if case != "stores" and status != "ok":
                continue
            record = groups[case].setdefault(key, {"n": 0, "cents": 0})
            record["n"] += 1
            record["cents"] += amount
        yield i + 1, store, status, amount, day


def write_xlsx(path, records, count, wide):
    # A stored worksheet with a long unselected column exercises files >256 MiB.
    end = "F" if wide else "E"
    header = HEADER + ("memo",) if wide else HEADER
    memo = "unselected-" * 10
    with ZipFile(ROOT / "assets" / "example.xlsx") as template, ZipFile(
        path, "w", ZIP_STORED if wide else ZIP_DEFLATED, compresslevel=None if wide else 1
    ) as book:
        sheet = "xl/worksheets/sheet1.xml"
        for part in template.namelist():
            if part != sheet:
                book.writestr(part, template.read(part))
        with book.open(sheet, "w") as w:
            w.write(b'<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">')
            w.write(f'<dimension ref="A1:{end}{count+1}"/><sheetData><row r="1">'.encode())
            for c, text in zip("ABCDEF", header):
                w.write(f'<c r="{c}1" t="inlineStr"><is><t>{text}</t></is></c>'.encode())
            w.write(b"</row>")
            for k, shop, status, cents, day in records:
                i = k + 1
                extra = f'<c r="F{i}" t="inlineStr"><is><t>{memo}</t></is></c>' if wide else ""
                w.write((
                    f'<row r="{i}"><c r="A{i}"><v>{k}</v></c><c r="B{i}"><v>{shop}</v></c>'
                    f'<c r="C{i}" t="inlineStr"><is><t>{status}</t></is></c>'
                    f'<c r="D{i}"><v>{cents}</v></c><c r="E{i}"><v>{day}</v></c>{extra}</row>'
                ).encode())
            w.write(b"</sheetData></worksheet>")


def reference(groups, case):
    if case in ("total", "unique"):
        return [groups[None]]
    if case == "daily":
        return [dict(day=k, **groups[k]) for k in sorted(groups)]
    # Stable sort retains first encounter order on equal amounts.
    return [dict(store_id=k, **groups[k]) for k in sorted(
        groups, key=lambda k: groups[k]["cents"], reverse=True
    )[:10]]
