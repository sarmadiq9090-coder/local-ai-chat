#!/usr/bin/env python3
"""Fetch and verify the pinned stable-diffusion.cpp engine (engine/SD_PIN.toml) at BUILD time.

    python -I tools/fetch_sd.py --out target/engine/sd   # download, verify, extract (x64)
    python -I tools/fetch_sd.py --list                   # also print the zip listing
    python -I tools/fetch_sd.py --check                  # verify the cached zip only

Same checks as tools/fetch_engine.py: downloads go to --cache (default:
%LOCALAPPDATA%/LemonEngineCache, or ~/.cache/lemon-engine), must match the
pinned size and SHA-256, and only the files in `ship` (inside the zip's
`zip_dir` folder) are extracted to --out, flat. A zip that fails the check is
deleted and the script exits non-zero. Standard library only. Lemon itself
never downloads the image engine.
"""

import argparse
import hashlib
import os
import sys
import tomllib
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PIN = ROOT / "engine" / "SD_PIN.toml"
URL_PREFIX = "https://github.com/leejet/stable-diffusion.cpp/releases/download/"


def default_cache() -> Path:
    base = os.environ.get("LOCALAPPDATA")
    return Path(base) / "LemonEngineCache" if base else Path.home() / ".cache" / "lemon-engine"


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def verify(path: Path, spec: dict) -> str | None:
    """None if the file matches the pin, else the reason."""
    if not path.is_file():
        return "missing"
    size = path.stat().st_size
    if size != spec["size"]:
        return f"size {size} != pinned {spec['size']}"
    digest = sha256(path)
    if digest != spec["sha256"]:
        return f"sha256 {digest} != pinned {spec['sha256']}"
    return None


def download(url: str, dest: Path) -> None:
    if not url.startswith(URL_PREFIX):
        sys.exit(f"refusing unexpected URL: {url}")
    tmp = dest.with_suffix(dest.suffix + ".part")
    print(f"downloading {url}")
    with urllib.request.urlopen(url, timeout=60) as r, open(tmp, "wb") as f:
        while block := r.read(1 << 20):
            f.write(block)
    tmp.replace(dest)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--arch", choices=["x64"], action="append", help="default: all (x64 only)")
    ap.add_argument("--cache", type=Path, default=default_cache())
    ap.add_argument("--out", type=Path, help="extract the shipped files here (one --arch only)")
    ap.add_argument("--list", action="store_true", help="print each zip's contents")
    ap.add_argument("--check", action="store_true", help="verify cached zips; never download")
    a = ap.parse_args()

    pin = tomllib.loads(PIN.read_text(encoding="utf-8"))
    prefix = pin["zip_dir"]
    arches = a.arch or list(pin["arch"])
    if a.out and len(arches) != 1:
        sys.exit("--out needs exactly one --arch")
    a.cache.mkdir(parents=True, exist_ok=True)
    ok = True
    for arch in arches:
        spec = pin["arch"][arch]
        zpath = a.cache / spec["url"].rsplit("/", 1)[1]  # the build is in the name
        problem = verify(zpath, spec)
        if problem and not a.check:
            download(spec["url"], zpath)
            problem = verify(zpath, spec)
        if problem:
            print(f"FAIL {arch}: {zpath.name}: {problem}", file=sys.stderr)
            if zpath.exists() and problem != "missing":
                zpath.unlink()
            ok = False
            continue
        print(f"ok   {arch}: {zpath.name} {spec['size']} B sha256 {spec['sha256']}")
        with zipfile.ZipFile(zpath) as z:
            names = {i.filename: i for i in z.infolist()}
            if a.list:
                for i in z.infolist():
                    print(f"     {i.file_size:>10}  {i.filename}")
            missing = [f for f in spec["ship"] if prefix + f not in names]
            if missing:
                print(f"FAIL {arch}: not in zip: {missing}", file=sys.stderr)
                ok = False
                continue
            if a.out:
                a.out.mkdir(parents=True, exist_ok=True)
                total = 0
                for f in spec["ship"]:
                    # Flat names only (taken from the pin): no path tricks.
                    if "/" in f or "\\" in f or ".." in f:
                        sys.exit(f"bad ship entry: {f}")
                    info = names[prefix + f]
                    (a.out / f).write_bytes(z.read(info))
                    total += info.file_size
                print(f"     extracted {len(spec['ship'])} files, {total} B, to {a.out}")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
