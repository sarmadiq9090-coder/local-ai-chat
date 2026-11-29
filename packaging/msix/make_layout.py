#!/usr/bin/env python3
"""Lay out one MSIX package folder per CPU for makeappx (store.yml, pack.ps1).

    python3 packaging/msix/make_layout.py --exes DIR --engines DIR --models DIR --out OUT [--version 3.0.0]

--exes holds the release exes: local-ai-chat-x64.exe and local-ai-chat-arm64.exe
(built with `--features store`). --engines holds x64/ and arm64/ folders made by
`python -I tools/fetch_engine.py --arch <a> --out <engines>/<a>`. --models holds the
starter chat model and the embedding model .gguf files.

Which models ship is NOT written here: it is read from src/engine/catalog.rs, the
entry with `starter: true` (catalog::starter()) plus the Embed entry (bge-m3).
Each file is checked against the catalog's size and SHA-256 (--skip-sha: size only,
for a local test), then copied to <package>/models/starter/.

For each exe present, OUT/<arch>/ gets local-ai-chat.exe, engine/, models/starter/,
Assets/, LICENSE.txt, THIRD-PARTY-NOTICES.txt and an AppxManifest.xml filled from
identity.json, Cargo.toml's version and the CPU. OUT/identity.txt says which
identity was used. While identity.json still has a TODO, the `test` identity is
used and the run says so (exit code 0; the Store would refuse such a package).

--placeholder-models is for a LOCAL TEST ONLY: it writes tiny stand-in files
instead of the real models (not valid GGUF, never for upload).
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import sys
from xml.sax.saxutils import escape

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
# release asset -> MSIX ProcessorArchitecture
EXES = {"local-ai-chat-x64.exe": "x64", "local-ai-chat-arm64.exe": "arm64"}
EXE_NAME = "local-ai-chat.exe"  # the Application Executable in AppxManifest.xml
CATALOG = os.path.join(ROOT, "src", "engine", "catalog.rs")
FIELDS = ("name", "publisher", "publisherDisplayName", "displayName")


def cargo_version():
    with open(os.path.join(ROOT, "Cargo.toml"), encoding="utf-8") as f:
        m = re.search(r'^version\s*=\s*"([^"]+)"', f.read(), re.M)
    return m.group(1)


def msix_version(v):
    """3.0.0 -> 3.0.0.0. The Store keeps the fourth part for itself (0)."""
    parts = v.split(".")
    if not 1 <= len(parts) <= 3 or not all(p.isdigit() and int(p) <= 65535 for p in parts):
        raise ValueError(f"version {v!r} is not X.Y.Z with numbers up to 65535")
    return ".".join(parts + ["0"] * (4 - len(parts)))


def check_identity(ident):
    name, pub = ident["name"], ident["publisher"]
    if not re.fullmatch(r"[A-Za-z0-9.-]{3,50}", name):
        raise ValueError(f"identity name {name!r}: 3-50 letters, digits, '.' or '-'")
    if not re.fullmatch(r"CN=[^,]+(,\s*[A-Z]+=[^,]+)*", pub):
        raise ValueError(f"publisher {pub!r} must look like CN=...")
    for k in ("publisherDisplayName", "displayName"):
        if not ident[k].strip() or len(ident[k]) > 256:
            raise ValueError(f"{k} must be 1-256 characters")


def pick_identity(path):
    """(identity, is_test)."""
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    real = {k: data.get(k, "") for k in FIELDS}
    if any("TODO" in v or not v for v in real.values()):
        test = {k: data["test"][k] for k in FIELDS}
        check_identity(test)
        return test, True
    check_identity(real)
    return real, False


def catalog_entries():
    """[{id, repo, revision, kind, file, size, sha256, starter}] parsed from src/engine/catalog.rs."""
    with open(CATALOG, encoding="utf-8") as f:
        text = f.read()
    entries = []
    for block in re.split(r"\n    CatalogEntry \{", text)[1:]:
        block = block.split("\n    },", 1)[0]

        def get(pattern):
            m = re.search(pattern, block)
            if not m:
                sys.exit(f"{CATALOG}: cannot read {pattern!r} from a catalog entry")
            return m.group(1)

        entries.append({
            "id": get(r'id: "([^"]+)"'),
            "repo": get(r'repo: "([^"]+)"'),
            "revision": get(r'revision: "([0-9a-f]{40})"'),
            "kind": get(r"kind: Kind::(\w+)"),
            "file": get(r'file: "([^"]+\.(?:gguf|bin|onnx|safetensors))"'),  # .bin: whisper speech, .onnx: the read-aloud voice, .safetensors: an image VAE
            "size": int(get(r"size: ([\d_]+)").replace("_", "")),
            "sha256": get(r'sha256: "([0-9a-f]{64})"'),
            "starter": get(r"starter: (true|false)") == "true",
        })
    return entries


def shipped_models():
    """The models in the package: the starter chat model and the embedding model."""
    entries = catalog_entries()
    starters = [e for e in entries if e["starter"]]
    embeds = [e for e in entries if e["kind"] == "Embed"]
    if len(starters) != 1 or starters[0]["kind"] != "Chat":
        sys.exit("catalog.rs must have exactly one starter chat model")
    if len(embeds) != 1:
        sys.exit("catalog.rs must have exactly one embedding model")
    models = [starters[0], embeds[0]]
    for m in models:
        under(os.getcwd(), m["file"])  # reject a bad catalog file name early
    return models


MODEL_FILE_RE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]*\.gguf")


def under(root, name):
    """root/name, only if `name` is a plain *.gguf file name and the resolved path stays
    under `root` (a catalog entry such as "../x.gguf" must not escape either folder)."""
    if not MODEL_FILE_RE.fullmatch(name) or ".." in name:
        sys.exit(f"catalog file name {name!r} is not a plain .gguf file name")
    base = os.path.realpath(root)
    path = os.path.realpath(os.path.join(base, name))
    if os.path.dirname(path) != base:
        sys.exit(f"{name!r} resolves outside {root}")
    return path


def file_sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 22), b""):
            h.update(block)
    return h.hexdigest()


def check_model(entry, path, skip_sha):
    if not os.path.isfile(path):
        sys.exit(f"missing model {path} (catalog entry {entry['id']})")
    if os.path.getsize(path) != entry["size"]:
        sys.exit(f"{path}: {os.path.getsize(path)} bytes, the catalog says {entry['size']}")
    if not skip_sha and file_sha256(path) != entry["sha256"]:
        sys.exit(f"{path}: SHA-256 differs from the catalog's")


def fill(template, values):
    out = template
    for k, v in values.items():
        out = out.replace("{{" + k + "}}", escape(v, {'"': "&quot;"}))
    left = re.findall(r"\{\{[A-Z_]+\}\}", out)
    if left:
        raise ValueError(f"unfilled placeholders: {left}")
    return out


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--exes", required=True, help="folder with local-ai-chat-x64.exe, local-ai-chat-arm64.exe")
    ap.add_argument("--engines", required=True, help="folder with x64/ and arm64/ (tools/fetch_engine.py output)")
    ap.add_argument("--models", help="folder with the starter and embedding .gguf files (see catalog.rs)")
    ap.add_argument("--skip-sha", action="store_true", help="check model sizes only (local test)")
    ap.add_argument("--placeholder-models", action="store_true", help="LOCAL TEST ONLY: tiny stand-in model files")
    ap.add_argument("--out", required=True)
    ap.add_argument("--version", default=None, help="X.Y.Z (default: Cargo.toml)")
    ap.add_argument("--identity", default=os.path.join(HERE, "identity.json"))
    ap.add_argument("--require-all", action="store_true", help="fail unless both exes are there")
    args = ap.parse_args(argv)

    version = msix_version((args.version or cargo_version()).lstrip("v"))
    ident, is_test = pick_identity(args.identity)
    with open(os.path.join(HERE, "AppxManifest.xml"), encoding="utf-8") as f:
        template = f.read()

    models = shipped_models()
    if not args.models and not args.placeholder_models:
        sys.exit("give --models DIR (or --placeholder-models for a local test)")
    if args.models and not args.placeholder_models:
        for m in models:
            check_model(m, under(args.models, m["file"]), args.skip_sha)

    os.makedirs(args.out, exist_ok=True)
    made = []
    for exe, arch in EXES.items():
        src = os.path.join(args.exes, exe)
        if not os.path.isfile(src):
            if args.require_all:
                sys.exit(f"missing {src}")
            print(f"skip {arch}: no {exe}")
            continue
        with open(src, "rb") as f:
            if f.read(2) != b"MZ":
                sys.exit(f"{src} is not a Windows program")
        engine = os.path.join(args.engines, arch)
        if not os.path.isfile(os.path.join(engine, "llama-server.exe")):
            sys.exit(f"{engine}: no llama-server.exe (run tools/fetch_engine.py --arch {arch})")
        dest = os.path.join(args.out, arch)
        shutil.rmtree(dest, ignore_errors=True)
        shutil.copytree(os.path.join(HERE, "Assets"), os.path.join(dest, "Assets"))
        shutil.copyfile(src, os.path.join(dest, EXE_NAME))
        shutil.copytree(engine, os.path.join(dest, "engine"))
        starter_dir = os.path.join(dest, "models", "starter")
        os.makedirs(starter_dir)
        for m in models:
            target = under(starter_dir, m["file"])
            if args.placeholder_models:
                with open(target, "wb") as f:
                    f.write(b"PLACEHOLDER - not a model (local packaging test only)\n")
            else:
                shutil.copyfile(under(args.models, m["file"]), target)
        # Licences: Lemon's own, and every crate's, engine's and model's (tools/make_notices.py).
        shutil.copyfile(os.path.join(ROOT, "LICENSE"), os.path.join(dest, "LICENSE.txt"))
        shutil.copyfile(os.path.join(ROOT, "THIRD-PARTY-NOTICES.txt"), os.path.join(dest, "THIRD-PARTY-NOTICES.txt"))
        manifest = fill(template, {
            "IDENTITY_NAME": ident["name"],
            "PUBLISHER": ident["publisher"],
            "PUBLISHER_DISPLAY_NAME": ident["publisherDisplayName"],
            "DISPLAY_NAME": ident["displayName"],
            "VERSION": version,
            "ARCH": arch,
        })
        with open(os.path.join(dest, "AppxManifest.xml"), "w", encoding="utf-8", newline="\r\n") as f:
            f.write(manifest)
        made.append(arch)
    if not made:
        sys.exit("no exes found")

    kind = "TEST identity (identity.json still has a TODO; the Store will refuse this package)" if is_test else "Partner Center identity"
    summary = (
        f"version={version}\narchs={' '.join(made)}\ntest={'true' if is_test else 'false'}\n"
        f"name={ident['name']}\npublisher={ident['publisher']}\n"
        f"models={' '.join(m['file'] for m in models)}\n"
        f"placeholder={'true' if args.placeholder_models else 'false'}\n"
    )
    with open(os.path.join(args.out, "identity.txt"), "w", encoding="utf-8") as f:
        f.write(summary)
    print(f"MSIX layouts for {', '.join(made)}, version {version}, {kind}: {ident['name']} / {ident['publisher']}")
    print(f"models from catalog.rs: {', '.join(m['file'] for m in models)}")
    if args.placeholder_models:
        print("::warning::PLACEHOLDER models: local test only, not for upload.")
    if is_test:
        print("::warning::identity.json still has a TODO: built with the TEST identity, not for upload.")


if __name__ == "__main__":
    main()
