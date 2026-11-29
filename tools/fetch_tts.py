#!/usr/bin/env python3
"""Fetch and verify the pinned ONNX Runtime for read-aloud (engine/TTS_PIN.toml) at BUILD time.

    python -I tools/fetch_tts.py --arch x64 --out target/engine/tts   # download, verify, extract
    python -I tools/fetch_tts.py --list                               # also print the archive listing
    python -I tools/fetch_tts.py --check                              # verify cached archives only

Same checks as tools/fetch_whisper.py: downloads go to --cache (default:
%LOCALAPPDATA%/LemonEngineCache, or ~/.cache/lemon-engine), must match the
pinned size and SHA-256, and only the files in `ship` (inside the archive's
`dir` folder) are extracted to --out, flat. An archive that fails the check is
deleted and the script exits non-zero. Standard library only. The portable
build fetches the same archive at run time (src/engine/extras.rs).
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
PIN = ROOT / "engine" / "TTS_PIN.toml"
URL_PREFIX = "https://github.com/k2-fsa/sherpa-onnx/releases/download/"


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


def extract(z: zipfile.ZipFile, prefix: str, ship: list[str], out: Path | None, label: str) -> bool:
    names = {i.filename: i for i in z.infolist() if not i.is_dir()}
    missing = [f for f in ship if prefix + f not in names]
    if missing:
        print(f"FAIL {label}: not in archive: {missing}", file=sys.stderr)
        return False
    if out:
        out.mkdir(parents=True, exist_ok=True)
        total = 0
        for f in ship:
            # Flat names only (taken from the pin): no path tricks.
            if "/" in f or "\\" in f or ".." in f:
                sys.exit(f"bad ship entry: {f}")
            m = names[prefix + f]
            (out / f).write_bytes(z.read(m))
            total += m.file_size
        print(f"     extracted {len(ship)} files, {total} B, to {out}")
    return True


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--arch", choices=["x64", "arm64"], action="append", help="default: all")
    ap.add_argument("--cache", type=Path, default=default_cache())
    ap.add_argument("--out", type=Path, help="extract the shipped files here (one --arch only)")
    ap.add_argument("--list", action="store_true", help="print each archive's contents")
    ap.add_argument("--check", action="store_true", help="verify cached archives; never download")
    a = ap.parse_args()

    pin = tomllib.loads(PIN.read_text(encoding="utf-8"))
    arches = a.arch or list(pin["arch"])
    if a.out and len(arches) != 1:
        sys.exit("--out needs exactly one --arch")
    a.cache.mkdir(parents=True, exist_ok=True)
    ok = True
    for arch in arches:
        spec = pin["arch"][arch]
        apath = a.cache / spec["url"].rsplit("/", 1)[1]
        problem = verify(apath, spec)
        if problem and not a.check:
            download(spec["url"], apath)
            problem = verify(apath, spec)
        if problem:
            print(f"FAIL {arch}: {apath.name}: {problem}", file=sys.stderr)
            if apath.exists() and problem != "missing":
                apath.unlink()
            ok = False
            continue
        print(f"ok   {arch}: {apath.name} {spec['size']} B sha256 {spec['sha256']}")
        with zipfile.ZipFile(apath) as z:
            if a.list:
                for m in z.infolist():
                    print(f"     {m.file_size:>10}  {m.filename}")
            if not extract(z, spec["dir"], spec["ship"], a.out, arch):
                ok = False
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
