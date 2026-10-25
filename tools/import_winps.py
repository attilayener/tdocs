"""Adds the Windows PowerShell module reference (NetTCPIP, Storage, Hyper-V, NetSecurity, Dism, ...) to
docs/powershell/ from the MicrosoftDocs/windows-powershell-docs repo (Windows Server 2025 docset). Run after
import_powershell.py, which owns the core modules; a cmdlet it already has is not added again.
Needs git + network (sparse clone into .cache/)."""
import glob
import os
import re
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import mdtext  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "docs", "powershell", "man", "powershell")
REPO = os.path.join(ROOT, ".cache", "winps-docs")
DOCSET = "docset/winserver2025-ps"
# modules found on a Windows client or commonly used for administration; the rest of the docset is
# server roles (ADFS, DHCP/DNS server, failover clusters, ...) that would triple the pack
MODULES = """ActiveDirectory AppLocker Appx BitLocker BitsTransfer BranchCache ConfigCI Defender DeliveryOptimization Dism
DnsClient EventTracingManagement GroupPolicy Hyper-V International LanguagePackManagement MMAgent
Microsoft.Windows.Bcd.Cmdlets NetAdapter NetConnection NetEventPacketCapture NetLbfo NetNat NetQos NetSecurity
NetSwitchTeam NetTCPIP NetworkConnectivityStatus NetworkTransition PcsvDevice PnpDevice PrintManagement
ProcessMitigations ScheduledTasks SecureBoot SmbShare SmbWitness StartLayout Storage TLS TroubleshootingPack
TrustedPlatformModule UEV VpnClient Wdac WindowsDeveloperLicense WindowsSearch WindowsUpdate""".split()


def ensure_repo():
    if not os.path.isdir(REPO):
        os.makedirs(os.path.dirname(REPO), exist_ok=True)
        subprocess.run(["git", "clone", "-q", "--depth", "1", "--filter=blob:none", "--sparse",
                        "https://github.com/MicrosoftDocs/windows-powershell-docs.git", REPO], check=True)
    subprocess.run(["git", "-C", REPO, "sparse-checkout", "set", *[f"{DOCSET}/{m}" for m in MODULES]], check=True)


def slug(name):
    return re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")


def synopsis(body):
    m = re.search(r"##\s+SYNOPSIS\s*\n+(.*?)(?:\n\s*\n|\n##)", body, re.S)
    return re.sub(r"\s+", " ", m.group(1)).strip() if m else ""


def main():
    ensure_repo()
    os.makedirs(OUT, exist_ok=True)
    used = {os.path.splitext(f)[0] for f in os.listdir(OUT)}
    n = 0
    for mod in MODULES:
        for path in sorted(glob.glob(os.path.join(REPO, *DOCSET.split("/"), mod, "*.md"))):
            stem = os.path.splitext(os.path.basename(path))[0]
            if stem.lower() in ("index", "readme"):
                continue
            pid = slug(stem.replace("_", "-"))
            if pid in used:
                continue
            src = open(path, encoding="utf-8", errors="replace").read()
            meta, body = mdtext.parse_front_matter(src)
            title = meta.get("title") or stem
            if isinstance(title, list):
                title = stem
            syn = synopsis(body)
            name_line = f"{title} - {syn}" if syn else title
            text = mdtext.convert(src, f"powershell.{pid}", "PowerShell", name_line=name_line)
            if len(text) < 300:
                continue
            used.add(pid)
            with open(os.path.join(OUT, pid + ".txt"), "w", encoding="utf-8", newline="\n") as f:
                f.write(text)
            n += 1
    print("windows powershell pages", n)


if __name__ == "__main__":
    main()
