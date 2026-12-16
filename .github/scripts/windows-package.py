"""Package the matching Wintun runtime next to the executable."""

import hashlib
import io
import os
import struct
import urllib.request
import zipfile
from pathlib import Path

URL = "https://www.wintun.net/builds/wintun-0.14.1.zip"
SHA256 = "07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51"
ARCHES = {"x86_64": ("amd64", 0x8664), "aarch64": ("arm64", 0xAA64), "i686": ("x86", 0x014C)}


def verify_arch(binary, expected):
    offset = struct.unpack_from("<I", binary, 0x3C)[0]
    signature, machine = struct.unpack_from("<4sH", binary, offset)
    if signature != b"PE\0\0" or machine != expected:
        raise ValueError(f"expected Windows machine {expected:#x}, found {machine:#x}")


def package(target, system, archive):
    if hashlib.sha256(archive).hexdigest() != SHA256:
        raise ValueError("unexpected Wintun archive checksum")
    arch, machine = ARCHES[target.split("-")[0]]
    exe = Path("target", target, "release", "p2p-vpn.exe").read_bytes()
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        dll = source.read(f"wintun/bin/{arch}/wintun.dll")
        license_text = source.read("wintun/LICENSE.txt")
    verify_arch(exe, machine)
    verify_arch(dll, machine)
    with zipfile.ZipFile(f"p2p-vpn-{system}.zip", "w", zipfile.ZIP_DEFLATED) as out:
        out.writestr("p2p-vpn.exe", exe)
        out.writestr("wintun.dll", dll)
        out.writestr("Wintun-LICENSE.txt", license_text)


if __name__ == "__main__":
    with urllib.request.urlopen(URL, timeout=60) as response:
        package(os.environ["TARGET"], os.environ["SYSTEM"], response.read())
