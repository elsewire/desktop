#!/usr/bin/env python3
"""Check chat routing and Qt networking in the prepared upstream tree."""

import argparse
import re
import tomllib
from pathlib import Path

DESKTOP = Path(__file__).resolve().parents[1]

# References to the base class's signals remain necessary when using the
# offline manager. The TCP abstraction delegates to the disabled socket classes.
NETWORK = re.compile(
    rb"\bQNetworkAccessManager\b(?!::)"
    rb"|\b(?:QHostInfo|QDnsLookup|QWebSocket)\b"
    rb"|(?:\.|->)\s*connectToHost(?:Encrypted)?\s*\("
    rb"|setUseSystemConfiguration\(true\)"
)


def check(root):
    telegram = root / "Telegram"
    source = telegram / "SourceFiles"
    version = tomllib.loads((DESKTOP / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    header = (source / "core/version.h").read_text(encoding="utf-8")
    resources = (telegram / "Resources/winrc/Telegram.rc").read_bytes()
    if f'AppVersionStr = "{version}";' not in header:
        raise ValueError("Desktop and worker versions differ")
    for field in ("FileVersion", "ProductVersion"):
        numeric = f"{field.upper()} {version.replace('.', ',')},0".encode()
        label = f'VALUE "{field}", "{version}.0"'.encode()
        if numeric not in resources or label not in resources:
            raise ValueError(f"Unexpected Windows {field}")
    for name in ("LEGAL", "LICENSE", "NOTICE.md", "LICENSE-APACHE", "BUILDING.md"):
        if (root / name).read_bytes() != (DESKTOP / name).read_bytes():
            raise ValueError(f"Unexpected {name} in prepared source")
    for path in (DESKTOP / "native").glob("*"):
        if path.suffix in {".cpp", ".h"}:
            if (source / "elsewire" / path.name).read_bytes() != path.read_bytes():
                raise ValueError(f"Unexpected native source {path.name}")
    # The upstream modern chat composer would display local echoes without
    # sending anything to the worker. Projected chats use HistoryWidget.
    router = (source / "mainwidget.cpp").read_text(encoding="utf-8")
    composer = (source / "history/history_widget.cpp").read_text(encoding="utf-8")
    if not re.search(
        r"if \(peerId && !Elsewire::projected\(peerId\.value\)\s+"
        r"&& \(OptionUseNewChatView\.value\(\) \|\| params\.fromNews\)\)",
        router,
    ) or "Elsewire::send(peer.value, text," not in composer:
        raise ValueError("Projected chats must route sends to the Elsewire worker")
    offline = source / "offline_network.h"
    if offline.read_bytes() != (DESKTOP / "packaging" / offline.name).read_bytes():
        raise ValueError("Offline manager mismatch")
    if b"custom_api_id" in (telegram / "configure.py").read_bytes():
        raise ValueError("Upstream credential discovery is enabled")
    for directory in (source, *telegram.glob("lib_*")):
        for path in directory.rglob("*"):
            if path.suffix not in {".cpp", ".h"} or path == offline:
                continue
            if path.is_relative_to(source / "test"):
                continue
            data = path.read_bytes()
            if path == source / "mtproto/connection_tcp.cpp":
                data = data.replace(b"_socket->connectToHost(_address, _port);", b"", 1)
            if NETWORK.search(data):
                raise ValueError(f"Review Qt network access in {path.relative_to(root)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    check(parser.parse_args().source)
