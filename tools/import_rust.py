"""Builds docs/rust/ from the Rust docs (book, reference, Cargo book, Rust by Example, Nomicon, error codes).

    python tools/import_rust.py [path-to-rust-html]

Without an argument the current stable rust-docs package is downloaded from static.rust-lang.org (no Rust
install needed, the same result on every machine); a path to an existing html folder skips the download.

Pages: rust.book-*, rust.ref-*, rust.cargo-*, rust.rbe-*, rust.nomicon-*, rust.eNNNN (error codes).
"""
import glob
import hashlib
import os
import re
import shutil
import sys
import tarfile
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from htmltext import convert  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "docs", "rust", "man", "rust")
OLD_DIRS = {"es", "ja", "ko", "zh", "first-edition", "second-edition", "2018-edition", "css", "fonts", "theme", "img"}
SKIP = {"print", "index", "toc", "404", "not_found", "SUMMARY", "README", "contributors", "CHANGELOG"}


CACHE = os.path.join(ROOT, ".cache", "rust-docs")
CHANNEL = "https://static.rust-lang.org/dist/channel-rust-stable.toml"
# the html is the same for every target; this package is just the one that is always published
TARGET = "x86_64-unknown-linux-gnu"
WANT = ("book/", "reference/", "cargo/", "rust-by-example/", "nomicon/", "error_codes/")


def download(url, dest):
    req = urllib.request.Request(url, headers={"User-Agent": "tdocs-docs-import"})
    with urllib.request.urlopen(req, timeout=300) as r, open(dest, "wb") as o:
        shutil.copyfileobj(r, o)


def default_html():
    """Downloads the stable rust-docs package (once per release) and returns its html folder."""
    os.makedirs(CACHE, exist_ok=True)
    req = urllib.request.Request(CHANNEL, headers={"User-Agent": "tdocs-docs-import"})
    toml = urllib.request.urlopen(req, timeout=60).read().decode("utf-8")
    block_key = f"[pkg.rust-docs.target.{TARGET}]"
    if block_key not in toml:
        sys.exit(f"rust-docs manifest format changed: no {block_key} section")
    block = toml.split(block_key, 1)[1].split("\n[", 1)[0]
    url_m = re.search(r'^xz_url = "(.+?)"', block, re.M)
    hash_m = re.search(r'^xz_hash = "(.+?)"', block, re.M)
    if not url_m or not hash_m:
        sys.exit("rust-docs manifest format changed: xz_url/xz_hash not found")
    url = url_m.group(1)
    want_hash = hash_m.group(1)
    root = os.path.join(CACHE, os.path.basename(url).replace(".tar.xz", ""))
    html = os.path.join(root, "rust-docs", "share", "doc", "rust", "html")
    if os.path.isdir(html):
        return html
    archive = os.path.join(CACHE, os.path.basename(url))
    print("downloading", url, flush=True)
    download(url, archive)
    if hashlib.sha256(open(archive, "rb").read()).hexdigest() != want_hash:
        sys.exit("rust-docs download is corrupt (hash mismatch)")
    prefix = os.path.basename(url).replace(".tar.xz", "") + "/rust-docs/share/doc/rust/html/"
    with tarfile.open(archive) as tar:
        for m in tar:
            if m.isfile() and m.name.startswith(prefix) and m.name[len(prefix):].startswith(WANT):
                dest = os.path.join(CACHE, *m.name.split("/"))
                os.makedirs(os.path.dirname(dest), exist_ok=True)
                with tar.extractfile(m) as src, open(dest, "wb") as out:
                    shutil.copyfileobj(src, out)
    os.remove(archive)
    return html


def is_main(tag, attrs):
    return tag == "main"


def slugify(name):
    name = re.sub(r"^(ch\d+-\d+-|appendix-\d+-|chapter_\d+_|\d+-)", "", name)
    name = re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")
    return name or "index"


def import_book(html_root, sub, prefix, label, used, recursive=True):
    base = os.path.join(html_root, sub)
    pattern = "**/*.html" if recursive else "*.html"
    n = 0
    for path in sorted(glob.glob(os.path.join(base, pattern), recursive=recursive)):
        stem = os.path.splitext(os.path.basename(path))[0]
        if stem in SKIP:
            continue
        rel = os.path.relpath(path, base)
        if set(rel.split(os.sep)[:-1]) & OLD_DIRS:
            continue
        if os.sep in rel and sub == "cargo":
            parts = rel.split(os.sep)
            if parts[0] == "commands" and not stem.startswith("cargo"):
                continue
        slug = slugify(stem)
        pid = f"{prefix}-{slug}"
        k = 2
        while pid in used:
            pid = f"{prefix}-{slug}-{k}"
            k += 1
        used.add(pid)
        html = open(path, encoding="utf-8", errors="replace").read()
        text = convert(html, is_main, stem, f"rust.{pid}", label,
                       skip_classes={"nav-chapters", "mobile-nav-chapters", "buttons", "boring", "menu-bar",
                                     "play-button", "clip-button", "header-link"})
        if len(text) < 300 or "no longer distributed" in text:
            continue
        with open(os.path.join(OUT, pid + ".txt"), "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
        n += 1
    return n


def import_errors(html_root):
    n = 0
    for path in sorted(glob.glob(os.path.join(html_root, "error_codes", "E*.html"))):
        stem = os.path.splitext(os.path.basename(path))[0]
        html = open(path, encoding="utf-8", errors="replace").read()
        text = convert(html, is_main, stem, f"rust.{stem.lower()}", "Rust",
                       skip_classes={"nav-chapters", "mobile-nav-chapters", "buttons", "boring", "menu-bar"})
        with open(os.path.join(OUT, stem.lower() + ".txt"), "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
        n += 1
    return n


def main():
    html_root = sys.argv[1] if len(sys.argv) > 1 else default_html()
    shutil.rmtree(os.path.join(ROOT, "docs", "rust"), ignore_errors=True)
    os.makedirs(OUT)
    used = set()
    total = 0
    for sub, prefix, label in [("book", "book", "Rust book"), ("reference", "ref", "Rust reference"),
                               ("cargo", "cargo", "Cargo book"), ("rust-by-example", "rbe", "Rust by Example"),
                               ("nomicon", "nomicon", "Rustonomicon")]:
        n = import_book(html_root, sub, prefix, label, used)
        print(sub, n)
        total += n
    n = import_errors(html_root)
    print("error codes", n)
    print("total", total + n)


if __name__ == "__main__":
    main()
