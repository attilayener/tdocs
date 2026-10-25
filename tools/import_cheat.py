"""Builds docs/cheat/ from two community cheat-sheet repos, the same content cheat.sh serves:
  - cheat/cheatsheets  (CC0-1.0)  one file per command, optional YAML front matter
  - chubin/cheat.sheets (MIT)     cheat.sh's own sheets, plus `_lang/topic` language snippets
Short example-driven pages in the same man style as the tldr import (docs/cmd).
Needs git + network (shallow clones into .cache/)."""
import glob
import os
import re
import shutil
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from meta import write_meta  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "docs", "cheat", "man", "cheat")
CACHE = os.path.join(ROOT, ".cache")
IND = " " * 7

# (cache dir, git url, label shown in the page footer)
CHEATSHEETS = ("cheatsheets", "https://github.com/cheat/cheatsheets.git", "cheat/cheatsheets (CC0)")
CHEAT_SHEETS = ("cheat.sheets", "https://github.com/chubin/cheat.sheets.git", "chubin/cheat.sheets (MIT)")


def ensure_repo(src):
    path = os.path.join(CACHE, src[0])
    if os.path.isdir(path):
        if subprocess.run(["git", "-C", path, "pull", "-q", "--ff-only"], check=False).returncode != 0:
            print(f"  warning: could not update {src[0]}, using the cached checkout as-is", flush=True)
    else:
        os.makedirs(CACHE, exist_ok=True)
        subprocess.run(["git", "clone", "-q", "--depth", "1", src[1], path], check=True)
    return path


def read(path):
    with open(path, encoding="utf-8", errors="replace", newline="") as f:
        return f.read().replace("\r\n", "\n").replace("\r", "\n")


def page_id(name):
    """File name -> page id part: lower case, only [a-z0-9_+-]."""
    return re.sub(r"[^a-z0-9_+]+", "-", name.lower()).strip("-")


def split_front_matter(text):
    """Returns (front matter dict-ish text, body). Only `tags: [a, b]` is used."""
    if text.startswith("---\n"):
        end = text.find("\n---", 4)
        if end != -1:
            return text[4:end], text[end + 4:].lstrip("\n")
    return "", text


def tags_of(front):
    m = re.search(r"^tags:\s*\[(.*?)\]", front, re.M)
    return [t.strip() for t in m.group(1).split(",") if t.strip()] if m else []


def is_banner(line):
    """`# ------` / `#` separator lines carry no text."""
    return not re.sub(r"[#\-=_*\s]", "", line)


def blocks_of(body):
    """Blank-line separated blocks as (comments, commands). Leading `#` lines are the description,
    the rest is code (a `#` inside code stays a code line)."""
    out = []
    for raw in re.split(r"\n\s*\n", body.strip("\n")):
        lines = raw.rstrip().split("\n")
        i = 0
        comments = []
        while i < len(lines) and lines[i].lstrip().startswith("#"):
            text = lines[i].lstrip()[1:].strip()
            if not is_banner(lines[i].lstrip()):
                comments.append(text)
            i += 1
        out.append((comments, [l.rstrip() for l in lines[i:] if l.strip()]))
    return [b for b in out if b[0] or b[1]]


def convert(name, body, tags, source, header_block):
    """`header_block`: the first comment-only block is `# name` + description (cheat.sheets style)."""
    blocks = blocks_of(body)
    desc = ""
    norm = lambda t: re.sub(r"\W", "", t.lower())
    if header_block and blocks and not blocks[0][1] and blocks[0][0] and norm(blocks[0][0][0]) == norm(name):
        desc = " ".join(blocks.pop(0)[0][1:]).strip()
    if not desc:
        desc = "cheat sheet" + (f" ({', '.join(tags)})" if tags else "")
    desc = re.sub(r"\s+", " ", desc)
    h = f"CHEAT.{page_id(name).upper()}(1)"
    pad = max(2, 80 - len(h) * 2 - len("Sandbox manual"))
    out = [f"{h}{' ' * (pad // 2)}Sandbox manual{' ' * (pad - pad // 2)}{h}", ""]
    out += [IND + "NAME", "", IND + f"{name} - {desc}", ""]
    out += [IND + "EXAMPLES", ""]
    n = 0
    for comments, cmds in blocks:
        text = " ".join(c for c in comments if c)
        if cmds:
            if text:
                out += [IND + text, ""]
            out += [IND + "  " + c for c in cmds] + [""]
            n += 1
        elif text:
            out += [IND + text, ""]
    if not n:
        return None
    while out and out[-1] == "":
        out.pop()
    out += ["", "cheat manual".ljust(40) + "from " + source, ""]
    return "\n".join(out)


def files_of(root, skip):
    """(name, path) for every sheet under `root`; sub-folders join with '-'."""
    for path in sorted(glob.glob(os.path.join(root, "**", "*"), recursive=True)):
        rel = os.path.relpath(path, root).replace(os.sep, "/")
        if not os.path.isfile(path) or any(rel == s or rel.startswith(s + "/") for s in skip):
            continue
        if rel.startswith(".") or "/." in rel or rel.lower().startswith(("readme", "license")):
            continue
        if rel.endswith((".yaml", ".yml", ".json", ".md", ".txt")) and "/" not in rel:
            continue
        yield rel.replace("/", " ").strip(), path


def main():
    a = ensure_repo(CHEATSHEETS)
    b = ensure_repo(CHEAT_SHEETS)
    shutil.rmtree(os.path.join(ROOT, "docs", "cheat"), ignore_errors=True)
    os.makedirs(OUT)
    seen = set()
    counts = {CHEATSHEETS[2]: 0, CHEAT_SHEETS[2]: 0}

    def emit(name, text, source):
        pid = page_id(name)
        if not pid or pid in seen or not text:
            return
        seen.add(pid)
        with open(os.path.join(OUT, pid + ".txt"), "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
        counts[source] += 1

    for name, path in files_of(a, [".git", ".github"]):
        front, body = split_front_matter(read(path))
        emit(name, convert(name, body, tags_of(front), CHEATSHEETS[2], False), CHEATSHEETS[2])
    sheets = os.path.join(b, "sheets")
    for name, path in files_of(sheets, []):
        # `_python/1line` -> `python 1line`; `_info.yaml` and friends are metadata
        name = name.lstrip("_")
        if os.path.basename(path).startswith("_") or path.endswith((".yaml", ".yml")):
            continue
        emit(name, convert(name, read(path), [], CHEAT_SHEETS[2], True), CHEAT_SHEETS[2])
    print("cheat pages", sum(counts.values()), counts)
    write_meta(
        "cheat",
        name="Community cheat sheets",
        source="https://github.com/cheat/cheatsheets and https://github.com/chubin/cheat.sheets (the content behind cheat.sh)",
        upstream_version="git HEAD",
        license="CC0-1.0 (cheat/cheatsheets), MIT (chubin/cheat.sheets)",
        license_url="https://github.com/cheat/cheatsheets/blob/master/.github/LICENSE.txt",
    )


if __name__ == "__main__":
    main()
