#!/usr/bin/env python3
"""Turn the release archives in one folder into every other package.

    tools/package.py out

Reads out/colchis-<os>-<arch>.tar.gz and writes, beside them: checksums, Python wheels, the npm
package, the Claude Desktop bundle, the Homebrew formula, the Scoop manifest, the Python index
page and server.json. Standard library only."""

import base64, gzip, hashlib, io, json, pathlib, stat, struct, sys, tarfile, zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = pathlib.Path(sys.argv[1]).resolve()
VERSION = next(l.split('"')[1] for l in (ROOT / "Cargo.toml").read_text().splitlines() if l.startswith("version"))
REPO = "https://github.com/draconitic-labs/colchis"
FILES = f"{REPO}/releases/download/v{VERSION}"
ABOUT = json.loads((ROOT / "npm/package.json").read_text())["description"]
NAME = "io.github.draconitic-labs/colchis"
WHEELS = {
    # The Linux builds are static, so they run on any distribution.
    "linux-x86_64": "manylinux_2_17_x86_64.manylinux2014_x86_64.musllinux_1_1_x86_64",
    "linux-arm64": "manylinux_2_17_aarch64.manylinux2014_aarch64.musllinux_1_1_aarch64",
    "macos-arm64": "macosx_11_0_arm64",
    "macos-x86_64": "macosx_10_12_x86_64",
    "windows-x86_64": "win_amd64",
}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def program(label):
    name = "colchis.exe" if "windows" in label else "colchis"
    with tarfile.open(OUT / f"colchis-{label}.tar.gz") as t:
        return name, t.extractfile(name).read()


def add(z, name, data, run=False):
    info = zipfile.ZipInfo(name, (2020, 1, 1, 0, 0, 0))
    info.compress_type = zipfile.ZIP_DEFLATED
    info.external_attr = (stat.S_IFREG | (0o755 if run else 0o644)) << 16
    z.writestr(info, data)


def wheel(label, tag):
    exe, data = program(label)
    meta = f"colchis-{VERSION}.dist-info"
    readme = (ROOT / "README.md").read_text()
    about = "\n".join(
        [
            "Metadata-Version: 2.4",
            "Name: colchis",
            f"Version: {VERSION}",
            f"Summary: {ABOUT}",
            "License-Expression: MIT",
            "License-File: LICENSE",
            "Author: Draconitic Labs",
            "Keywords: mcp,web,search,markdown,pdf,open-data,agents",
            "Requires-Python: >=3.8",
            "Project-URL: Homepage, https://draconitic.com/colchis",
            f"Project-URL: Source, {REPO}",
            f"Project-URL: Releases, {REPO}/releases",
            "Classifier: Environment :: Console",
            "Classifier: Programming Language :: Rust",
            "Classifier: Topic :: Internet :: WWW/HTTP",
            "Classifier: Topic :: Text Processing :: Markup :: Markdown",
            "Description-Content-Type: text/markdown",
            "",
            readme,
        ]
    )
    files = [
        (f"colchis-{VERSION}.data/scripts/{exe}", data),
        (f"{meta}/METADATA", about.encode()),
        (f"{meta}/WHEEL", ("Wheel-Version: 1.0\nGenerator: colchis\nRoot-Is-Purelib: false\n" + "".join(f"Tag: py3-none-{t}\n" for t in tag.split("."))).encode()),
        (f"{meta}/licenses/LICENSE", (ROOT / "LICENSE").read_bytes()),
        (f"{meta}/licenses/THIRD_PARTY_LICENSES.md", (ROOT / "THIRD_PARTY_LICENSES.md").read_bytes()),
    ]
    record = "".join(f"{n},sha256={base64.urlsafe_b64encode(hashlib.sha256(d).digest()).rstrip(b'=').decode()},{len(d)}\n" for n, d in files)
    path = OUT / "wheels" / f"colchis-{VERSION}-py3-none-{tag}.whl"
    path.parent.mkdir(exist_ok=True)
    with zipfile.ZipFile(path, "w") as z:
        for n, d in files:
            add(z, n, d, "scripts/" in n)
        add(z, f"{meta}/RECORD", record + f"{meta}/RECORD,,\n")
    return path


def npm(sums):
    pack = json.loads((ROOT / "npm/package.json").read_text())
    pack["version"], pack["sums"] = VERSION, sums
    files = {"package.json": json.dumps(pack, indent=2).encode() + b"\n", "colchis.js": (ROOT / "npm/colchis.js").read_bytes()}
    files["README.md"], files["LICENSE"] = (ROOT / "README.md").read_bytes(), (ROOT / "LICENSE").read_bytes()
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.USTAR_FORMAT) as t:
        for name, data in files.items():
            info = tarfile.TarInfo(f"package/{name}")
            info.size, info.mode, info.mtime = len(data), 0o755 if name.endswith(".js") else 0o644, 1577836800
            t.addfile(info, io.BytesIO(data))
    (OUT / "colchis-npm.tgz").write_bytes(gzip.compress(raw.getvalue(), 9, mtime=0))


def universal():
    """Both Mac builds in one file, as lipo makes it."""
    slices = [(0x01000007, 3, program("macos-x86_64")[1]), (0x0100000C, 0, program("macos-arm64")[1])]
    head, body, at = struct.pack(">II", 0xCAFEBABE, len(slices)), b"", 1 << 14
    for cpu, sub, data in slices:
        head += struct.pack(">IIIII", cpu, sub, at, len(data), 14)
        body += data + b"\0" * (-len(data) % (1 << 14))
        at = (1 << 14) + len(body)
    return head.ljust(1 << 14, b"\0") + body


def bundle():
    """One file that Claude Desktop installs with a double click."""
    tools = [("search", "Answers a question with passages, sources and dates."), ("read", "Up to 10 pages or PDFs as Markdown."), ("map", "Lists a site's pages."), ("crawl", "Reads a section of a site and keeps it for later searches."), ("extract", "Pulls named fields out of a page with CSS selectors."), ("verify", "Checks that the sources of a text exist, are the works it says, were not retracted, and hold the words quoted from them."), ("library", "Finds a data source and shows how to call it."), ("get", "Fetches typed records from a data source.")]
    run = lambda f: {"command": f"${{__dirname}}/{f}", "args": ["mcp"]}
    manifest = {
        "manifest_version": "0.3",
        "name": "colchis",
        "display_name": "Colchis",
        "version": VERSION,
        "description": ABOUT,
        "author": {"name": "Draconitic Labs", "url": "https://draconitic.com"},
        "repository": {"type": "git", "url": REPO},
        "homepage": "https://draconitic.com/colchis",
        "support": f"{REPO}/issues",
        "icon": "icon.png",
        "server": {"type": "binary", "entry_point": "colchis-macos", "mcp_config": {**run("colchis-macos"), "platform_overrides": {"win32": run("colchis.exe"), "linux": run("colchis-linux")}}},
        "tools": [{"name": n, "description": d} for n, d in tools],
        "keywords": ["web", "search", "pdf", "markdown", "open data"],
        "license": "MIT",
        "compatibility": {"platforms": ["darwin", "win32", "linux"]},
    }
    with zipfile.ZipFile(OUT / "colchis.mcpb", "w") as z:
        add(z, "manifest.json", json.dumps(manifest, indent=2))
        add(z, "icon.png", (ROOT / "assets/icon.png").read_bytes())
        for name, data in {"colchis-macos": universal(), "colchis.exe": program("windows-x86_64")[1], "colchis-linux": program("linux-x86_64")[1]}.items():
            add(z, name, data, True)


def main():
    labels = [l for l in WHEELS if (OUT / f"colchis-{l}.tar.gz").exists()]
    if missing := set(WHEELS) - set(labels):
        print("missing:", *sorted(missing), file=sys.stderr)
    sums = {}
    for l in labels:
        f = f"colchis-{l}.tar.gz"
        sums[f] = sha((OUT / f).read_bytes())
        (OUT / f"{f}.sha256").write_text(f"{sums[f]}  {f}\n")
    links = ""
    for l in labels:
        p = wheel(l, WHEELS[l])
        links += f'<a href="{FILES}/{p.name}#sha256={sha(p.read_bytes())}" data-requires-python="&gt;=3.8">{p.name}</a><br>\n'
    (OUT / "simple.html").write_text(f'<!DOCTYPE html>\n<html><head><meta charset="utf-8"><meta name="pypi:repository-version" content="1.0"><title>colchis</title></head><body>\n{links}</body></html>\n')
    npm(sums)
    if missing:
        return
    bundle()

    s = lambda l: sums[f"colchis-{l}.tar.gz"]
    block = lambda l: f'      url "{FILES}/colchis-{l}.tar.gz"\n      sha256 "{s(l)}"\n'
    (OUT / "colchis.rb").write_text(f'''class Colchis < Formula
  desc "Read web pages and PDFs, search named sites, query 44 public data sources"
  homepage "https://draconitic.com/colchis"
  version "{VERSION}"
  license "MIT"

  on_macos do
    on_arm do
{block("macos-arm64")}    end
    on_intel do
{block("macos-x86_64")}    end
  end
  on_linux do
    on_arm do
{block("linux-arm64")}    end
    on_intel do
{block("linux-x86_64")}    end
  end

  def install
    bin.install "colchis"
    doc.install "README.md", "DATA_SOURCES.md", "THIRD_PARTY_LICENSES.md"
  end

  test do
    assert_match version.to_s, shell_output("#{{bin}}/colchis --version")
    assert_match "pypi.package", shell_output("#{{bin}}/colchis library pypi")
  end
end
''')
    (OUT / "colchis.json").write_text(json.dumps({
        "version": VERSION, "description": ABOUT, "homepage": "https://draconitic.com/colchis", "license": "MIT",
        "architecture": {"64bit": {"url": f"{FILES}/colchis-windows-x86_64.tar.gz", "hash": s("windows-x86_64")}},
        "bin": "colchis.exe", "checkver": {"github": REPO},
        "autoupdate": {"architecture": {"64bit": {"url": f"{REPO}/releases/download/v$version/colchis-windows-x86_64.tar.gz"}}},
    }, indent=2) + "\n")
    server = json.loads((ROOT / "server.json").read_text())
    server["version"] = VERSION
    stdio = {"type": "stdio"}
    server["packages"] = [
        {"registryType": "mcpb", "identifier": f"{FILES}/colchis.mcpb", "fileSha256": sha((OUT / "colchis.mcpb").read_bytes()), "transport": stdio},
        {"registryType": "oci", "identifier": f"ghcr.io/draconitic-labs/colchis:{VERSION}", "transport": stdio},
    ]
    (OUT / "server.json").write_text(json.dumps(server, indent=2) + "\n")


main()
