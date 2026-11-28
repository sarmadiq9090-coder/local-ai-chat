#!/usr/bin/env python3
"""Download the models that go in the Store package (CI, store.yml).

    python -I packaging/msix/fetch_models.py --out DIR

Which models: the same two make_layout.py ships, read from src/engine/catalog.rs
(the `starter: true` chat model and the embedding model), downloaded from the
pinned Hugging Face revision and accepted only when size and SHA-256 match the
catalog (a bad file is deleted and the script exits non-zero). Standard library only.
"""
import argparse
import os
import sys
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # -I drops the script dir
import make_layout  # noqa: E402


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--out", required=True)
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    for m in make_layout.shipped_models():
        path = os.path.join(args.out, m["file"])
        url = f"https://huggingface.co/{m['repo']}/resolve/{m['revision']}/{m['file']}"
        if not (os.path.isfile(path) and os.path.getsize(path) == m["size"]):
            print(f"downloading {m['file']} ({m['size'] / 1e6:.0f} MB)", flush=True)
            with urllib.request.urlopen(url) as r, open(path, "wb") as f:
                while block := r.read(1 << 22):
                    f.write(block)
        try:
            make_layout.check_model(m, path, skip_sha=False)
        except SystemExit:
            os.remove(path)
            raise
        print(f"ok {m['file']}")


if __name__ == "__main__":
    main()
