"""Adds selected Linux kernel documentation pages (docs.kernel.org) to docs/linux/, next to the man pages:
networking topics that have no man page of their own. Run after import_linux.py.

    bonding   Linux Ethernet Bonding Driver HOWTO (modes, options, sysfs, examples)
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from fetchutil import fetch  # noqa: E402
from htmltext import convert  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "docs", "linux", "man", "linux")
BASE = "https://www.kernel.org/doc/html/latest/"
PAGES = [("networking/bonding", "bonding", "Linux Ethernet Bonding Driver HOWTO")]
SKIP_CLASSES = {"headerlink", "sphinxsidebar", "related", "footer", "highlight-none-hide"}


def is_body(tag, attrs):
    return tag == "div" and "body" in (attrs.get("class") or "").split()


def main():
    os.makedirs(OUT, exist_ok=True)
    n = 0
    for path, name, title in PAGES:
        html = fetch(BASE + path + ".html")
        text = convert(html, is_body, name, f"linux.{name}", "Linux kernel documentation", skip_classes=SKIP_CLASSES)
        if len(text) < 2000:
            print("thin", name, len(text))
            continue
        # a NAME section makes `tdocs bonding` find the page (aliases come from it)
        head, _, rest = text.partition("\n")
        text = head + "\n\n       NAME\n\n       " + name + " - " + title + "\n" + rest
        with open(os.path.join(OUT, name + ".txt"), "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
        n += 1
    print("kernel doc pages", n)


if __name__ == "__main__":
    main()
