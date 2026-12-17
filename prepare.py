#!/usr/bin/env python3
"""Materialize the pinned upstream tree in a fresh directory, ready for CMake."""

import argparse
import hashlib
import os
import shutil
import subprocess
import tarfile
import tempfile
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
VERSION = "7.5.3"
ROOT = f"tdesktop-{VERSION}-full"
URL = f"https://github.com/telegramdesktop/tdesktop/releases/download/v{VERSION}/{ROOT}.tar.gz"
SHA256 = "f7bdd838062e48ffa977965d7c6582d3a345473fb2bf704d663a0b7ea3007435"


def extract(archive, temporary):
    with archive.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != SHA256:
            raise ValueError(f"Unexpected SHA-256 for Telegram Desktop {VERSION}")
        stream.seek(0)
        with tarfile.open(fileobj=stream, mode="r:gz") as source:
            # All symlinks in this release belong to Linux input methods.
            # Unprivileged Windows accounts cannot reliably create them.
            members = (m for m in source if os.name != "nt" or not m.issym())
            source.extractall(temporary, members=members, filter="data")
    return temporary / ROOT


def replace_block(path, start, end, replacement):
    text = path.read_text(encoding="utf-8")
    first = text.index(start)
    last = text.index(end, first)
    path.write_text(text[:first] + replacement + text[last:], encoding="utf-8", newline="\n")


def configure(root):
    telegram = root / "Telegram"
    src = telegram / "SourceFiles"
    # Remove the upstream sample credentials without replicating them in a diff.
    replace_block(
        telegram / "cmake/telegram_options.cmake",
        "option(TDESKTOP_API_TEST ",
        "if (DESKTOP_APP_DISABLE_AUTOUPDATE)",
        """if (DEFINED TDESKTOP_API_TEST OR DEFINED TDESKTOP_API_ID OR DEFINED TDESKTOP_API_HASH)
    message(FATAL_ERROR "Elsewire does not use Telegram credentials")
endif()
set(TDESKTOP_API_ID 0)
set(TDESKTOP_API_HASH 0)

""",
    )
    replace_block(
        src / "config.h",
        "#if defined TDESKTOP_API_ID",
        "#if Q_BYTE_ORDER",
        'constexpr auto ApiId = 0;\nconstexpr auto ApiHash = "";\n\n',
    )
    native = src / "elsewire"
    native.mkdir()
    for path in sorted((HERE / "native").iterdir()):
        if path.suffix in {".cpp", ".h"}:
            shutil.copyfile(path, native / path.name)
    if not (native / "bridge.cpp").is_file():
        raise FileNotFoundError("Missing native/bridge.cpp")
    shutil.copyfile(HERE / "packaging/offline_network.h", src / "offline_network.h")

    art = telegram / "Resources/art"
    icons = HERE / "assets/icons"
    for size in (16, 32, 48, 64, 128, 256, 512):
        for suffix, scale in (("", 1), ("@2x", 2)):
            pixels = size * scale
            icon = HERE / "assets/Elsewire.png" if pixels == 1024 else icons / f"{pixels}.png"
            shutil.copyfile(icon, art / f"icon{size}{suffix}.png")
    for name in ("logo_256.png", "logo_256_no_margin.png"):
        shutil.copyfile(icons / "256.png", art / name)
    shutil.copyfile(HERE / "assets/Elsewire.png", art / "icon_round512@2x.png")
    shutil.copyfile(icons / "Elsewire.ico", art / "icon256.ico")
    for name in ("NOTICE.md", "LICENSE-APACHE", "BUILDING.md"):
        shutil.copyfile(HERE / name, root / name)


def prepare(destination, archive):
    if destination.exists() or destination.is_symlink():
        raise FileExistsError(f"Refusing to overwrite {destination}")
    patch = shutil.which("patch")
    if not patch and os.name == "nt" and (git := shutil.which("git")):
        # Git for Windows includes GNU patch outside its default PATH.
        for directory in Path(git).parents[1:3]:
            candidate = directory / "usr/bin/patch.exe"
            if candidate.is_file():
                patch = candidate
                break
    if not patch or not Path(patch).is_file():
        raise FileNotFoundError("Install GNU patch or add it to PATH")
    destination.parent.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=destination.parent) as temp:
        temp = Path(temp)
        if archive is None:
            archive = temp / "upstream.tar.gz"
            with urllib.request.urlopen(URL, timeout=120) as source, archive.open("wb") as target:
                shutil.copyfileobj(source, target)
        root = extract(archive, temp)
        for name in ("native.patch", "isolation.patch"):
            # Feed LF bytes on stdin so MSYS patch never parses Win32 paths.
            with (HERE / name).open("rb") as patch_file:
                subprocess.run(
                    [patch, "-p1", "--binary", "--batch", "--forward", "--fuzz=0"],
                    cwd=root,
                    stdin=patch_file,
                    check=True,
                )
        configure(root)
        root.rename(destination)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--archive", type=Path, help="Local copy of the full .tar.gz release")
    args = parser.parse_args()
    prepare(args.destination, args.archive)
