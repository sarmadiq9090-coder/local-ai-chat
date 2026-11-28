#!/usr/bin/env python3
"""Flag copied text in the Windows knowledge pack (WP7: "zero copied sentences").

The pack (knowledge/windows-ar/*.md) must be our own wording. This tool looks
for any run of N consecutive words (default 8) that an article shares with a
reference text, and exits 1 if it finds one.

Reference texts come from either source (both may be given):

  --refs DIR          every .txt, .md, .htm or .html file under DIR (HTML is
                      reduced to its visible text). CI passes the folder of
                      reference excerpts it is allowed to hold; a missing or
                      empty folder is reported and is not an error.
  --fetch-cited DIR   download every URL listed in the articles'
                      `checked_against:` front matter into DIR (a local cache,
                      never committed) and compare against those pages. Needs
                      network, so it is a local check, not a CI step.

Only the article body and title are compared: front matter keys, URLs,
`inline code` (command syntax such as `sfc /scannow`) and «quoted UI labels»
(the exact names Windows shows) are left out, because those must match
Windows and its documentation. Words are compared after light normalisation:
case folding, Arabic diacritics and tatweel removed, alef/yaa/taa-marbuta
forms unified, Arabic-Indic digits mapped to ASCII.

  python3 -I tools/check_pack_overlap.py --self-test
  python3 -I tools/check_pack_overlap.py --refs tests/fixtures/pack-overlap-refs
  python3 -I tools/check_pack_overlap.py --fetch-cited "$TEMP/pack-refs"

Standard library only.
"""

from __future__ import annotations

import argparse
import hashlib
import html.parser
import pathlib
import re
import sys
import tempfile
import time
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
DEFAULT_PACK = ROOT / "knowledge" / "windows-ar"
REF_SUFFIXES = {".txt", ".md", ".htm", ".html"}

_DIACRITICS = re.compile("[ؐ-ًؚ-ٰٟۖ-ۭـ]")
_FOLD = str.maketrans(
    {
        "آ": "ا",  # alef with madda
        "أ": "ا",  # alef with hamza above
        "إ": "ا",  # alef with hamza below
        "ٱ": "ا",  # alef wasla
        "ى": "ي",  # alef maqsura -> yaa
        "ة": "ه",  # taa marbuta -> haa
        **{chr(0x0660 + i): str(i) for i in range(10)},
        **{chr(0x06F0 + i): str(i) for i in range(10)},
    }
)
_WORD = re.compile(r"\w+", re.UNICODE)
# Left out of the comparison: `inline code` (command syntax), URLs and
# «quoted UI labels» (the pack's convention for the exact names Windows shows,
# which must match Windows and its documentation).
_LEFT_OUT = re.compile(r"`[^`\n]*`|https?://\S+|«[^»\n]*»")


def words(text: str) -> list[str]:
    """Normalised word list of `text`."""
    text = _DIACRITICS.sub("", text.casefold()).translate(_FOLD)
    return _WORD.findall(text)


def ngrams(ws: list[str], n: int) -> dict[tuple[str, ...], int]:
    """Every n-gram of `ws`, mapped to the index of its first word."""
    out: dict[tuple[str, ...], int] = {}
    for i in range(len(ws) - n + 1):
        out.setdefault(tuple(ws[i : i + n]), i)
    return out


class _TextOnly(html.parser.HTMLParser):
    SKIP = {"script", "style", "noscript", "svg", "head"}

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.parts: list[str] = []
        self._skip = 0

    def handle_starttag(self, tag, attrs):  # noqa: ARG002
        if tag in self.SKIP:
            self._skip += 1
        elif tag in {"p", "li", "br", "div", "h1", "h2", "h3", "h4", "td", "tr"}:
            self.parts.append("\n")

    def handle_endtag(self, tag):
        if tag in self.SKIP and self._skip:
            self._skip -= 1

    def handle_data(self, data):
        if not self._skip:
            self.parts.append(data)


def html_text(raw: str) -> str:
    p = _TextOnly()
    p.feed(raw)
    p.close()
    return "".join(p.parts)


def read_ref(path: pathlib.Path) -> str:
    raw = path.read_bytes().decode("utf-8", errors="replace")
    if path.suffix.lower() in {".htm", ".html"} or raw.lstrip()[:15].lower().startswith(
        ("<!doctype", "<html")
    ):
        return html_text(raw)
    return raw


def split_article(raw: str) -> tuple[dict[str, str], str]:
    """(front matter as key -> raw value, body) of one pack file."""
    raw = raw.replace("\r\n", "\n")
    fm: dict[str, str] = {}
    body = raw
    if raw.startswith("---\n") and "\n---\n" in raw[4:]:
        head, body = raw[4:].split("\n---\n", 1)
        for line in head.splitlines():
            if ":" in line:
                k, v = line.split(":", 1)
                fm[k.strip()] = v.strip()
    return fm, body


def article_text(raw: str) -> str:
    """The comparable text of an article: title + body without inline code."""
    fm, body = split_article(raw)
    text = fm.get("title", "") + "\n" + body
    # Each left-out span becomes a distinct marker word, so a run of words
    # never bridges it and the marker matches no reference text.
    gap = iter(range(1_000_000))
    return _LEFT_OUT.sub(lambda _: f" xxgap{next(gap)}xx ", text)


def cited_urls(fm: dict[str, str]) -> list[str]:
    v = fm.get("checked_against", "")
    v = v.strip().removeprefix("[").removesuffix("]")
    return [u.strip() for u in v.split(",") if u.strip().startswith("https://")]


def find_overlaps(
    pack: dict[str, str], refs: dict[str, str], n: int
) -> list[tuple[str, str, str]]:
    """(article, reference, shared words) for every shared n-gram run.

    Neighbouring shared n-grams are merged into one run so a copied sentence
    is reported once.
    """
    ref_index: dict[tuple[str, ...], str] = {}
    for name, text in refs.items():
        for g in ngrams(words(text), n):
            ref_index.setdefault(g, name)
    hits: list[tuple[str, str, str]] = []
    for art, text in pack.items():
        ws = words(text)
        i = 0
        while i <= len(ws) - n:
            g = tuple(ws[i : i + n])
            if g in ref_index:
                j = i
                while j + 1 <= len(ws) - n and tuple(ws[j + 1 : j + 1 + n]) in ref_index:
                    j += 1
                hits.append((art, ref_index[g], " ".join(ws[i : j + n])))
                i = j + n
            else:
                i += 1
    return hits


def load_pack(pack_dir: pathlib.Path) -> dict[str, str]:
    return {
        p.name: p.read_text(encoding="utf-8")
        for p in sorted(pack_dir.glob("*.md"))
    }


def load_refs(ref_dir: pathlib.Path) -> dict[str, str]:
    return {
        str(p.relative_to(ref_dir)): read_ref(p)
        for p in sorted(ref_dir.rglob("*"))
        if p.is_file() and p.suffix.lower() in REF_SUFFIXES
    }


def fetch_cited(pack_raw: dict[str, str], cache: pathlib.Path) -> dict[str, str]:
    """Download each cited URL once (cached by URL hash) and return its text."""
    cache.mkdir(parents=True, exist_ok=True)
    urls = sorted({u for raw in pack_raw.values() for u in cited_urls(split_article(raw)[0])})
    out: dict[str, str] = {}
    for url in urls:
        f = cache / (hashlib.sha256(url.encode()).hexdigest()[:20] + ".html")
        if not f.exists():
            req = urllib.request.Request(url, headers={"User-Agent": "pack-overlap-check/1.0"})
            try:
                with urllib.request.urlopen(req, timeout=30) as r:  # noqa: S310 (https only)
                    f.write_bytes(r.read())
            except Exception as e:  # noqa: BLE001
                print(f"  could not fetch {url}: {e}", file=sys.stderr)
                continue
            time.sleep(0.5)
        out[url] = read_ref(f)
    return out


def self_test() -> None:
    copied = "افتح الإعدادات ثم اختر النظام ثم حول لترى مواصفات الجهاز كاملة"
    with tempfile.TemporaryDirectory() as tmp:
        t = pathlib.Path(tmp)
        (t / "pack").mkdir()
        (t / "refs").mkdir()
        (t / "pack" / "a.md").write_text(
            "---\nid: a\ntitle: مثال\nchecked_against: [https://example.invalid/x]\n---\n"
            f"# مثال\n\n## الخطوات\n1. {copied}.\n2. اكتب `sfc /scannow one two three four five six` ثم Enter.\n"
            "3. اختر «إظهار الملفات والمجلدات ومحركات الأقراص المخفية ثم موافق» هنا.\n",
            encoding="utf-8",
        )
        (t / "pack" / "b.md").write_text(
            "---\nid: b\ntitle: آخر\n---\n# آخر\nكلمات من سبع كلمات فقط لا أكثر هنا\n",
            encoding="utf-8",
        )
        # Reference: the copied run with diacritics and other alef/yaa forms,
        # inside HTML; a 7-word run shared with b.md; the command in a.md.
        (t / "refs" / "page.html").write_text(
            "<html><head><title>x</title><script>var a = 'كلمات من سبع كلمات فقط لا أكثر هنا';</script></head>"
            "<body><p>افْتَحْ الاعدادات ثُمَّ اختر النظام ثم حول لترى مواصفات الجهاز كاملة.</p>"
            "<p>كلمات من سبع كلمات فقط لا أكثر</p>"
            "<p>sfc /scannow one two three four five six</p>"
            "<p>إظهار الملفات والمجلدات ومحركات الأقراص المخفية ثم موافق</p></body></html>",
            encoding="utf-8",
        )
        pack = {k: article_text(v) for k, v in load_pack(t / "pack").items()}
        refs = load_refs(t / "refs")
        hits = find_overlaps(pack, refs, 8)
        assert len(hits) == 1, hits
        art, ref, run = hits[0]
        assert (art, ref) == ("a.md", "page.html"), hits
        assert run == " ".join(words(copied)), run
        # The script text is skipped and a 7-word run is below the threshold.
        assert not [h for h in hits if h[0] == "b.md"], hits
        # A lower threshold catches the 7-word run.
        assert any(h[0] == "b.md" for h in find_overlaps(pack, refs, 7))
        assert words("٠١٢ إلى") == ["012", "الي"], words("٠١٢ إلى")
        fm, _ = split_article((t / "pack" / "a.md").read_text(encoding="utf-8"))
        assert cited_urls(fm) == ["https://example.invalid/x"]
    print("check_pack_overlap self-test: ok")


def main() -> int:
    for s in (sys.stdout, sys.stderr):
        if hasattr(s, "reconfigure"):
            s.reconfigure(encoding="utf-8", errors="replace")
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--pack", type=pathlib.Path, default=DEFAULT_PACK)
    ap.add_argument("--refs", type=pathlib.Path, action="append", default=[])
    ap.add_argument("--fetch-cited", type=pathlib.Path, metavar="CACHE_DIR")
    ap.add_argument("-n", type=int, default=8, help="words per run (default 8)")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        self_test()
        if not a.refs and not a.fetch_cited:
            return 0
    pack_raw = load_pack(a.pack)
    if not pack_raw:
        print(f"no articles in {a.pack}", file=sys.stderr)
        return 2
    refs: dict[str, str] = {}
    for d in a.refs:
        if d.is_dir():
            refs.update(load_refs(d))
        else:
            print(f"reference folder {d} does not exist; nothing to compare there")
    if a.fetch_cited:
        refs.update(fetch_cited(pack_raw, a.fetch_cited))
    if not refs:
        print("no reference texts given; nothing to compare (not an error)")
        return 0
    pack = {k: article_text(v) for k, v in pack_raw.items()}
    hits = find_overlaps(pack, refs, a.n)
    for art, ref, run in hits:
        print(f"{art}: shares {len(run.split())} words with {ref}: {run}")
    print(
        f"{len(pack)} articles against {len(refs)} reference texts, "
        f"{a.n}-word runs: {len(hits)} shared"
    )
    return 1 if hits else 0


if __name__ == "__main__":
    sys.exit(main())
