"""Runs the docs importers, so the whole docs/ folder can be rebuilt from upstream.

    python tools/import_all.py                 every pack that has an importer
    python tools/import_all.py lua zig         only these packs
    python tools/import_all.py --missing       only packs whose docs/<pack> folder does not exist
                                               (a fresh clone: the generated packs are not in git)
    python tools/import_all.py --list          what would run, and which packs have no importer

Needs, on Linux, macOS and Windows alike: Python 3.8+, git, curl and network access. Windows 10/11
ship curl; pip install -r tools/requirements.txt adds the one Python package (pyyaml, for docker).
Everything is downloaded from upstream into .cache/: nothing comes from the machine it runs on.
Each importer replaces docs/<pack>, so the old folder is set aside first and put back if the
importer fails. Nothing is built or published here: run tools/build_packs.py afterwards.
"""
import os
import shutil
import subprocess
import sys
import shutil as _shutil
import time

TOOLS = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(TOOLS)
DOCS = os.path.join(ROOT, "docs")
BACKUP = os.path.join(ROOT, ".cache", "import_backup")


def ops(name):
    return [("import_ops.py", name)]


def webops(name):
    return [("import_webops.py", name)]


def langs(name):
    return [("import_langs.py", name)]


# pack -> importer steps, run in order: (script, *args)
IMPORTERS = {
    "apache": webops("apache"),
    "arch": [("import_arch.py",)],
    "bash": [("import_bash.py",)],
    "cheat": [("import_cheat.py",)],
    "cmd": [("import_tldr.py",)],
    "cpp": [("import_cpp.py",)],
    "csharp": [("import_csharp.py",)],
    "debref": webops("debref"),
    "docker": [("import_docker.py",)],
    "freebsd": webops("freebsd"),
    "git": [("import_git.py",)],
    "gnu": [("import_gnu.py",)],
    "go": [("import_go.py",)],
    "haproxy": webops("haproxy"),
    "java": langs("java"),
    "k8s": ops("k8s"),
    "kotlin": langs("kotlin"),
    "linux": [("import_linux.py",), ("import_kerneldocs.py",)],
    "lua": [("import_lua.py",)],
    "nginx": webops("nginx"),
    "node": [("import_node.py",)],
    "php": [("import_php.py",)],
    "powershell": [("import_powershell.py",), ("import_winps.py",)],
    "prometheus": ops("prometheus"),
    "python": [("import_pydocs.py",)],
    "rocky": ops("rocky"),
    "ruby": langs("ruby"),
    "rust": [("import_rust.py",)],
    "shellcheck": ops("shellcheck"),
    "sql": [("import_sql.py",)],
    "tools": [("import_tools.py",)],
    "ubuntu": ops("ubuntu"),
    "web": [("import_mdn.py",)],
    "webapi": [("import_mdnapi.py",)],
    "zig": [("import_zig.py",)],
}

# docs folders that no importer produces
NO_IMPORTER = {
    "c": "hand-maintained",
    "js": "hand-maintained",
    "py": "hand-maintained",
    "w3s": "personal-only, imported with tools/import_w3s.py on request",
}


# external programs / Python packages a pack's importers need besides the standard library
NEEDS_TOOLS = {"git": "https://git-scm.com/downloads", "curl": "https://curl.se/download.html"}
NEEDS_MODULES = {"docker": ("yaml", "pyyaml")}


def preflight(packs):
    """Returns a list of problems that would make the importers fail half way through."""
    problems = []
    if sys.version_info < (3, 8):
        problems.append("Python 3.8 or newer is needed")
    for tool, url in NEEDS_TOOLS.items():
        if not _shutil.which(tool):
            problems.append(f"'{tool}' is not on PATH (install it: {url})")
    for pack in packs:
        mod = NEEDS_MODULES.get(pack)
        if mod:
            try:
                __import__(mod[0])
            except ImportError:
                problems.append(f"{pack}: python package '{mod[1]}' is missing "
                                f"(python -m pip install -r tools/requirements.txt)")
    return problems


def run_pack(pack):
    """Runs the pack's importer steps. Returns True on success; on failure restores the old folder."""
    target = os.path.join(DOCS, pack)
    saved = os.path.join(BACKUP, pack)
    had = os.path.isdir(target)
    if had:
        shutil.rmtree(saved, ignore_errors=True)
        os.makedirs(BACKUP, exist_ok=True)
        os.replace(target, saved)
    ok = True
    for step in IMPORTERS[pack]:
        cmd = [sys.executable, os.path.join(TOOLS, step[0]), *step[1:]]
        print(f"  $ {' '.join(os.path.basename(c) if c == cmd[1] else c for c in cmd[1:])}", flush=True)
        if subprocess.run(cmd, cwd=ROOT).returncode != 0:
            ok = False
            break
    if not os.path.isdir(target) or not any(os.scandir(target)):
        ok = False
    if ok:
        if had:
            shutil.rmtree(saved, ignore_errors=True)
    elif had:
        shutil.rmtree(target, ignore_errors=True)
        os.replace(saved, target)
        print(f"  failed: kept the old docs/{pack}")
    return ok


def main():
    args = sys.argv[1:]
    flags = {a for a in args if a.startswith("--")}
    names = [a for a in args if not a.startswith("--")]
    unknown = flags - {"--list", "--missing"}
    if unknown or "-h" in args:
        print(__doc__)
        return 2
    for n in names:
        if n not in IMPORTERS:
            why = NO_IMPORTER.get(n)
            print(f"no importer for '{n}'" + (f" ({why})" if why else "") + f"; packs: {' '.join(IMPORTERS)}")
            return 2
    todo = names or list(IMPORTERS)
    if "--missing" in flags:
        todo = [p for p in todo if not os.path.isdir(os.path.join(DOCS, p))]
    if "--list" in flags:
        for p in todo:
            steps = "; ".join(" ".join(s) for s in IMPORTERS[p])
            print(f"{p:<11} {'present' if os.path.isdir(os.path.join(DOCS, p)) else 'missing':<8} {steps}")
        if not names:
            for p, why in NO_IMPORTER.items():
                print(f"{p:<11} {'present' if os.path.isdir(os.path.join(DOCS, p)) else 'missing':<8} no importer: {why}")
        return 0
    problems = preflight(todo)
    if problems:
        print("cannot start:")
        for pr in problems:
            print("  -", pr)
        return 2
    results = []
    for p in todo:
        print(f"== {p}", flush=True)
        t = time.time()
        try:
            ok = run_pack(p)
        except Exception as e:  # one broken pack must not stop the others
            print(f"  error: {type(e).__name__}: {e}", flush=True)
            ok = False
        results.append((p, ok, time.time() - t))
    print("\nsummary")
    for p, ok, secs in results:
        print(f"  {p:<11} {'ok' if ok else 'FAILED':<7} {secs:5.0f}s")
    if not results:
        print("  nothing to do")
    return 0 if all(ok for _, ok, _ in results) else 1


if __name__ == "__main__":
    sys.exit(main())
