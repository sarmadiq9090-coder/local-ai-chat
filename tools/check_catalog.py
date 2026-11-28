#!/usr/bin/env python3
"""Check every pinned model in src/engine/catalog.rs against Hugging Face.

Read-only: one anonymous GET per repo to the public HF API
(`/api/models/<repo>/tree/<revision>`). For each catalog file (model and
optional mmproj) the pinned size and SHA-256 must equal the LFS metadata at
the pinned revision. Exits 1 on any mismatch or missing file, so the weekly
CI job (.github/workflows/catalog.yml) turns red.

Usage: python3 -I tools/check_catalog.py [--catalog src/engine/catalog.rs]
"""

import argparse
import json
import re
import sys
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
API = "https://huggingface.co/api/models/{repo}/tree/{rev}"
# Read-aloud voices are in the repo's onnx/ folder (`catalog::TTS_DIR`).
TTS_DIR = "onnx/"


def parse_catalog(text):
    """[(id, repo, revision, [(file, size, sha256)])] from the Rust source."""
    out = []
    for block in re.split(r"\n    CatalogEntry \{", text)[1:]:
        get = lambda key: re.search(rf'\b{key}: "([^"]+)"', block).group(1)
        prefix = TTS_DIR if "kind: Kind::Tts" in block else ""
        files = [
            (prefix + f, int(size.replace("_", "")), sha)
            for f, size, sha in re.findall(
                r'CatalogFile \{\s*file: "([^"]+)",\s*size: ([0-9_]+),\s*sha256: "([0-9a-f]{64})"',
                block,
            )
        ]
        out.append((get("id"), get("repo"), get("revision"), files))
    return out


def fetch_tree(repo, rev):
    req = urllib.request.Request(
        API.format(repo=repo, rev=rev), headers={"User-Agent": "lemon-catalog-check"}
    )
    for attempt in range(3):
        try:
            with urllib.request.urlopen(req, timeout=60) as r:
                return {e["path"]: e for e in json.load(r)}
        except Exception as e:  # network hiccup: retry, then report
            err = e
            time.sleep(5 * (attempt + 1))
    raise RuntimeError(f"{repo}@{rev}: {err}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--catalog", default=str(ROOT / "src" / "engine" / "catalog.rs"))
    args = ap.parse_args()
    entries = parse_catalog(Path(args.catalog).read_text(encoding="utf-8"))
    if not entries:
        print("no catalog entries found", file=sys.stderr)
        return 1
    bad = 0
    for cid, repo, rev, files in entries:
        try:
            tree = {}
            for folder in sorted({n.rpartition("/")[0] for n, _, _ in files}):
                tree.update(fetch_tree(repo, rev + ("/" + folder if folder else "")))
        except Exception as e:
            print(f"FAIL {cid}: {e}")
            bad += 1
            continue
        for name, size, sha in files:
            lfs = (tree.get(name) or {}).get("lfs") or {}
            got = (lfs.get("size"), lfs.get("oid"))
            if got == (size, sha):
                print(f"ok   {cid}: {name} {size} B")
            else:
                print(f"FAIL {cid}: {name} pinned {size} B {sha}, HF has {got[0]} B {got[1]}")
                bad += 1
    print(f"{len(entries)} entries, {bad} problem(s)")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
