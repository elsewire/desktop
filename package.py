#!/usr/bin/env python3
"""Stage a local Elsewire Desktop build and its matching Rust worker."""

import argparse
import os
import shutil
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent


def stage(gui, destination, worker=None):
    if destination.exists() or destination.is_symlink():
        raise FileExistsError(f"Refusing to overwrite {destination}")
    if gui.name not in {"Elsewire", "Elsewire.exe"}:
        raise ValueError("Expected the patched Elsewire or Elsewire.exe target")
    name = "elsewire-worker" + gui.suffix
    if worker is None:
        worker = Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target")) / "release" / name
    if worker.name != name:
        raise ValueError(f"Expected {name} for {gui.name}")
    for path in (gui, worker):
        if not path.is_file() or path.stat().st_size == 0:
            raise FileNotFoundError(f"Missing executable or empty file at {path}")
        if not gui.suffix and not os.access(path, os.X_OK):
            raise ValueError(f"Missing execute permission on {path}")
    destination.parent.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=destination.parent) as temp:
        output = Path(temp) / "Elsewire"
        output.mkdir()
        for path in (gui, worker):
            shutil.copy2(path, output)
        if gui.suffix:
            d3d = Path("modules/x64/d3d/d3dcompiler_47.dll")
            if (gui.parent / d3d).is_file():
                (output / d3d.parent).mkdir(parents=True)
                shutil.copy2(gui.parent / d3d, output / d3d)
        for file in ("LICENSE", "LEGAL", "LICENSE-APACHE", "NOTICE.md", "BUILDING.md"):
            shutil.copyfile(HERE / file, output / file)
        output.rename(destination)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("gui", type=Path)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--worker", type=Path, help="Override the Cargo release binary path")
    args = parser.parse_args()
    stage(args.gui, args.destination, args.worker)
