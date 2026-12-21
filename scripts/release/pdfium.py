"""Pinned x64 PDFium binaries and licenses for the Windows test and release jobs."""
import argparse
import hashlib
from pathlib import Path
import struct
import urllib.request
from zipfile import ZipFile

WHEEL_URL = (
    "https://files.pythonhosted.org/packages/fe/7f/"
    "8aa446529fa14523e5c18f89e823afc95526689f76a75efe68a82a10d850/"
    "pypdfium2-5.15.2-py3-none-win_amd64.whl"
)
WHEEL_SHA256 = "74d1bace34fb01c660d0b64344d5a4b7d276942b7c6623c88ab59ea21c5acfbd"
DLL_SHA256 = "42d87f68957d745ce9377dfb1d8d63691e19082a7ec29ff421d22779d3142b29"


def pe_check(data, is_dll):
    start, = struct.unpack_from("<I", data, 0x3c)
    ident, machine = struct.unpack_from("<4sH", data, start)
    flags, magic = struct.unpack_from("<HH", data, start + 22)
    subsystem, = struct.unpack_from("<H", data, start + 24 + 68)
    if (data[:2], ident, machine, magic) != (b"MZ", b"PE\0\0", 0x8664, 0x20b):
        raise SystemExit("Expected x86-64 PE32+")
    if bool(flags & 0x2000) != is_dll or (not is_dll and subsystem != 2):
        raise SystemExit("Expected Windows GUI executable and PDFium DLL")


def decode_text(data):
    try:
        return data.decode("utf-8-sig")
    except UnicodeDecodeError:  # The FreeType license contains Latin-1.
        return data.decode("latin-1")


def pdfium(target, offline):
    target.mkdir(exist_ok=True, parents=True)
    # Extract data only. The Python bindings are never installed or executed.
    cache = target / "pdfium-8149-win64.whl"
    if not cache.is_file():
        if offline:
            raise SystemExit(f"Missing cached PDFium wheel: {cache}")
        with urllib.request.urlopen(WHEEL_URL, timeout=90) as response:
            data = response.read(16 * 1024 * 1024)
        if hashlib.sha256(data).hexdigest() != WHEEL_SHA256:
            raise SystemExit("Unexpected PDFium download")
        cache.write_bytes(data)
    if hashlib.sha256(cache.read_bytes()).hexdigest() != WHEEL_SHA256:
        raise SystemExit(f"Unexpected PDFium checksum. Check or remove {cache}")
    with ZipFile(cache) as archive:
        dll = archive.read("pypdfium2_raw/pdfium.dll")
        if hashlib.sha256(dll).hexdigest() != DLL_SHA256:
            raise SystemExit("Unexpected PDFium DLL")
        pe_check(dll, True)
        licenses = [
            (name.split("/licenses/")[1], decode_text(archive.read(name)))
            for name in sorted(archive.namelist())
            if "/licenses/BUILD_LICENSES/" in name and not name.endswith("/")
        ]
    return dll, licenses


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("dest", nargs="+", type=Path)
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    data, licenses = pdfium(Path("target"), args.offline)
    if not licenses:
        raise SystemExit("Missing PDFium licenses")
    for folder in args.dest:
        folder.mkdir(exist_ok=True, parents=True)
        (folder / "pdfium.dll").write_bytes(data)
    print(f"PDFium x64 verified, {len(licenses)} license files")
