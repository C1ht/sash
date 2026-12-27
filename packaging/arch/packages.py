# SPDX-License-Identifier: Apache-2.0
"""The part of tools/check-packages.sh that reads the package files."""
import io, os, re, socket, subprocess, sys, tarfile
from pathlib import Path

# What install-sash.sh installs and no package has, with the reason.
LEFT_OUT = {
    "etc/ananicy.d/sash.rules": "only for computers with ananicy; a package cannot choose",
}
PACKAGES = {"sash-desktop", "sash-core", "sash-text-editor", "sash-gallery", "sash-calculator",
            "sash-calendar", "sash-terminal", "sash-system-monitor", "sash-software", "sash-dm"}
LICENCES = {"LICENSE", "NOTICE", "RUST-LIBRARIES.txt", "RUST-STANDARD-LIBRARY.html",
            "OFL-DMSans.txt", "OFL-JetBrainsMono.txt", "LICENSE-tabler-icons.txt",
            "UNICODE-LICENSE.txt"}

# The two large ones are in sash-core, which every other package needs in its own version.
SHARED = {f"../sash-core/{name}" for name in LICENCES if name.startswith("RUST-")}


def read(path):
    """{name: (tar entry, content)} of a package."""
    raw = subprocess.run(["zstd", "-dcq", path], check=True, capture_output=True).stdout
    with tarfile.open(fileobj=io.BytesIO(raw)) as tar:
        return {m.name: (m, tar.extractfile(m).read() if m.isfile() else b"") for m in tar}


def folder(path):
    return {f.name: read(f) for f in sorted(Path(path).glob("*.pkg.tar.zst"))}


def compare(a, b):
    a, b, bad = folder(a), folder(b), 0
    if a.keys() != b.keys() or not a:
        sys.exit(f"FAIL: different packages: {sorted(a.keys() ^ b.keys())}")
    for name in a:
        files = sorted(n for n in a[name].keys() | b[name].keys()
                       if n not in a[name] or n not in b[name]
                       or a[name][n][1] != b[name][n][1]
                       or a[name][n][0].get_info() != b[name][n][0].get_info())
        bad += bool(files)
        print(f"{'differs' if files else 'same':8} {name} {' '.join(files[:8])}")
    sys.exit(bad and "FAIL: the builds differ")


def asked_for(asked, tree):
    """What install-sash.sh asked sudo to install: {path: (mode, content or None)}."""
    wanted = {}
    for line in Path(asked).read_text().splitlines():
        words = line.rstrip("\t").split("\t")
        if words[0] != "install":
            continue
        source, to = words[-2], words[-1].lstrip("/")
        to = re.sub(r"^usr/bin/\.(.*)\.new$", r"usr/bin/\1", to)
        program = source.startswith("target/release/")
        content = None if program else (Path(tree) / source).read_bytes()
        wanted[to] = (int(words[words.index("-m") + 1], 8), content)
    return wanted


def check(path, tree, asked, markers):
    problems, packages = [], {}
    wrong = problems.append
    for file, entries in folder(path).items():
        info = entries[".PKGINFO"][1].decode()
        field = lambda key, info=info: re.findall(rf"^{key} = (.*)$", info, re.M)
        packages[field("pkgname")[0]] = (file, entries, field)
    names = set(packages) - {"sash-keyring"}
    if names != PACKAGES:
        wrong(f"packages: {sorted(names ^ PACKAGES)}")
    versions = {p[2]("pkgver")[0] for p in packages.values()}
    if len(versions) != 1:
        wrong(f"several versions: {versions}")

    home, host = str(Path.home()).encode(), socket.gethostname().encode()
    mail = subprocess.run(["git", "config", "user.email"], capture_output=True).stdout.strip()
    private = [w for w in (home, host if len(host) > 5 else b"", mail) if w]
    markers = [m.encode() for m in Path(markers).read_text().splitlines()]
    everywhere = [m for m in markers if b"tests only" in m or m.startswith(b"SASH_DEBUG_")]
    everywhere += [b"All parts of sash-ui (never installed)", b"stand-in for sash-"]

    wanted, found = asked_for(asked, tree), {}
    # Other people's code with changes of ours (third_party): NOTICE and the list of
    # libraries must hold its licence.
    others = {f.parent.name: re.search(r"^Copyright .*$", f.read_text(), re.M)[0]
              for f in Path(tree).glob("third_party/*/LICENSE")}
    for name, (file, entries, field) in packages.items():
        if field("packager") != ["The Sash Authors"]:
            wrong(f"{name}: packager {field('packager')}")
        for depend in field("depend"):
            if depend.startswith("sash-") and depend.split("=")[1:] != [*versions]:
                wrong(f"{name}: depends on {depend}, not on exactly its own version")
        licences = set()
        for path_, (entry, content) in entries.items():
            where = f"{name}: {path_}"
            meta = path_.startswith(".")
            runs = path_.startswith("usr/bin/") or path_ == "usr/lib/sash/xwayland/Xwayland"
            if (entry.uid, entry.gid) != (0, 0):
                wrong(f"{where}: owner {entry.uid}:{entry.gid}")
            if entry.issym() and entry.linkname in SHARED:
                licences.add(Path(path_).name)
                continue
            if not (entry.isdir() or entry.isfile()):
                wrong(f"{where}: neither a file nor a folder")
            if entry.mode != (0o755 if entry.isdir() or runs else 0o644):
                wrong(f"{where}: mode {entry.mode:o}")
            for text in private:
                if text in content:
                    wrong(f"{where}: holds a name or path of this computer")
            for leak in re.findall(rb"(?<![\w.-])/(?:home|build)/[a-z][\w.-]*/[\w./-]*", content)[:3]:
                if not meta:
                    wrong(f"{where}: holds the path {leak.decode()}")
            if re.search(rb"BEGIN (PGP|RSA|EC|OPENSSH)? ?PRIVATE KEY", content):
                wrong(f"{where}: holds a private key")
            if entry.isdir() or meta:
                continue
            if path_.startswith(f"usr/share/licenses/{name}/"):
                licences.add(Path(path_).name)
                if not content.strip():
                    wrong(f"{where}: empty")
                for crate, owner in others.items():
                    if Path(path_).name in ("NOTICE", "RUST-LIBRARIES.txt") and not (
                            owner.encode() in content and f"{crate} ".encode() in content):
                        wrong(f"{where}: without the licence of third_party/{crate}")
                continue
            if name == "sash-keyring" and path_.startswith("usr/share/pacman/keyrings/sash"):
                continue
            found.setdefault(path_, []).append(name)
            if path_ not in wanted:
                wrong(f"{where}: install-sash.sh does not install it")
                continue
            mode, same = wanted[path_]
            if mode != entry.mode or (same is not None and same != content):
                wrong(f"{where}: not what install-sash.sh installs")
            if same is None:
                for marker in markers if path_ == "usr/bin/sash-wm" else everywhere:
                    if marker in content:
                        wrong(f"{where}: debug or test text: {marker.decode()}")
                if b".symtab" in content[-8192:]:
                    wrong(f"{where}: not stripped")
        if name in PACKAGES - {"sash-desktop"} and licences != LICENCES:
            wrong(f"{name}: licences {sorted(licences ^ LICENCES)}")
        script = entries.get(".INSTALL", (None, b""))[1].decode()
        code = re.sub(r'echo ".*"|#.*', "", script)
        for word in re.findall(r"\b(?:systemctl|systemd-\w+|ln|rm|mv|cp|install|chmod|chown|curl)\b", code):
            wrong(f"{name}: its install script runs {word}")

    for path_ in wanted:
        if path_ in LEFT_OUT:
            print(f"left out: /{path_} ({LEFT_OUT[path_]})")
        elif len(found.get(path_, [])) != 1:
            wrong(f"{path_}: in {found.get(path_, 'no package')}")

    print(f"{'package':22} {'download':>10} {'installed':>10}  files")
    total = [0, 0]
    for name, (file, entries, field) in packages.items():
        size = os.path.getsize(Path(path) / file), int(field("size")[0])
        total = [total[0] + size[0], total[1] + size[1]]
        count = sum(e.isfile() for e, _ in entries.values())
        print(f"{name:22} {size[0] / 1e6:7.2f} MB {size[1] / 1e6:7.2f} MB  {count}")
    print(f"{'all':22} {total[0] / 1e6:7.2f} MB {total[1] / 1e6:7.2f} MB")
    for problem in problems:
        print(f"FAIL: {problem}")
    sys.exit(bool(problems) or print(f"ok: {len(wanted)} installed files, version {versions.pop()}"))


{"check": check, "compare": compare}[sys.argv[1]](*sys.argv[2:])
