#!/usr/bin/env python3
"""Fetch and verify the pinned whisper.cpp engine (engine/WHISPER_PIN.toml) at BUILD time.

    python -I tools/fetch_whisper.py --arch x64 --out target/engine/whisper   # download, verify, extract
    python -I tools/fetch_whisper.py --list                                   # also print the zip listing
    python -I tools/fetch_whisper.py --check                                  # verify cached zips only
    python -I tools/fetch_whisper.py --build vulkan-x64 --zip <file> [--sha256 <hex>] --out <dir>

`--build` takes one of our own builds ([builds.*] in the pin, made by
.github/workflows/whisper-build.yml) from a LOCAL zip (the CI artifact); it is
never downloaded. While the pin's digest is a placeholder (all zeros, not run
in CI yet) the zip is accepted only with `--sha256` matching it, and the script
says loudly that it is unpinned.

Same checks as tools/fetch_engine.py: downloads go to --cache (default:
%LOCALAPPDATA%/LemonEngineCache, or ~/.cache/lemon-engine), must match the
pinned size and SHA-256, and only the files in `ship` (inside the zip's
`zip_dir` folder) are extracted to --out, flat. A zip that fails the check is
deleted and the script exits non-zero. Standard library only. Lemon itself
never downloads the speech engine.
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
PIN = ROOT / "engine" / "WHISPER_PIN.toml"
URL_PREFIX = "https://github.com/ggml-org/whisper.cpp/releases/download/"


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


PLACEHOLDER = "0" * 64


def extract(z: zipfile.ZipFile, prefix: str, ship: list[str], out: Path | None, label: str) -> bool:
    names = {i.filename: i for i in z.infolist()}
    missing = [f for f in ship if prefix + f not in names]
    if missing:
        print(f"FAIL {label}: not in zip: {missing}", file=sys.stderr)
        return False
    if out:
        out.mkdir(parents=True, exist_ok=True)
        total = 0
        for f in ship:
            # Flat names only (taken from the pin): no path tricks.
            if "/" in f or "\\" in f or ".." in f:
                sys.exit(f"bad ship entry: {f}")
            info = names[prefix + f]
            (out / f).write_bytes(z.read(info))
            total += info.file_size
        print(f"     extracted {len(ship)} files, {total} B, to {out}")
    return True


def local_build(pin: dict, a) -> int:
    """`--build NAME --zip FILE`: verify a local zip of our own build and extract it."""
    if not (a.build and a.zip):
        sys.exit("--build and --zip go together")
    spec = pin.get("builds", {}).get(a.build)
    if spec is None:
        sys.exit(f"no [builds.{a.build}] in {PIN.name}")
    digest = sha256(a.zip) if a.zip.is_file() else None
    if digest is None:
        sys.exit(f"FAIL {a.build}: {a.zip} not found")
    if spec["sha256"] == PLACEHOLDER:
        if not a.sha256:
            sys.exit(f"FAIL {a.build}: the pin has no digest yet (CI has not run); pass --sha256 <hex> of the artifact")
        if digest != a.sha256.lower():
            sys.exit(f"FAIL {a.build}: sha256 {digest} != --sha256 {a.sha256}")
        print(f"WARNING {a.build}: UNPINNED build (placeholder digest in {PIN.name}); "
              f"accepted by --sha256 {digest}. Put size {a.zip.stat().st_size} and this digest in the pin.")
    else:
        problem = verify(a.zip, spec)
        if problem:
            print(f"FAIL {a.build}: {a.zip.name}: {problem}", file=sys.stderr)
            return 1
        print(f"ok   {a.build}: {a.zip.name} {spec['size']} B sha256 {spec['sha256']}")
    with zipfile.ZipFile(a.zip) as z:
        if a.list:
            for i in z.infolist():
                print(f"     {i.file_size:>10}  {i.filename}")
        return 0 if extract(z, spec.get("zip_dir", ""), spec["ship"], a.out, a.build) else 1


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--arch", choices=["x64", "arm64"], action="append", help="default: all")
    ap.add_argument("--cache", type=Path, default=default_cache())
    ap.add_argument("--out", type=Path, help="extract the shipped files here (one --arch only)")
    ap.add_argument("--list", action="store_true", help="print each zip's contents")
    ap.add_argument("--check", action="store_true", help="verify cached zips; never download")
    ap.add_argument("--build", help="one of our own builds ([builds.*] in the pin), from --zip")
    ap.add_argument("--zip", type=Path, help="with --build: the local zip (the CI artifact)")
    ap.add_argument("--sha256", help="with --build: the zip's digest while the pin has a placeholder")
    a = ap.parse_args()

    pin = tomllib.loads(PIN.read_text(encoding="utf-8"))
    if a.build or a.zip:
        return local_build(pin, a)
    prefix = pin["zip_dir"]
    arches = a.arch or list(pin["arch"])
    if a.out and len(arches) != 1:
        sys.exit("--out needs exactly one --arch")
    a.cache.mkdir(parents=True, exist_ok=True)
    ok = True
    for arch in arches:
        spec = pin["arch"][arch]
        # The two arches' zips have different names; keep them apart from llama.cpp's.
        zpath = a.cache / ("whisper-" + pin["build"] + "-" + spec["url"].rsplit("/", 1)[1])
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
            if a.list:
                for i in z.infolist():
                    print(f"     {i.file_size:>10}  {i.filename}")
            if not extract(z, prefix, spec["ship"], a.out, arch):
                ok = False
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
