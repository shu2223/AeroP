"""Assemble an offline x86-64 package from built targets and explicitly selected reports."""
import argparse
import hashlib
import json
import shutil
import subprocess
import sys
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def sha(data):
    return hashlib.sha256(data).hexdigest()


def copy(src, dest):
    if src.is_symlink() or dest.exists():
        raise ValueError(f"refusing link or duplicate: {src.name}")
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(src, dest)
    if dest.suffix == ".sh":
        dest.write_bytes(dest.read_bytes().replace(b"\r\n", b"\n"))


def assemble(target, evidence, kernel_revision=None):
    version = tomllib.loads((ROOT / "p3/Cargo.toml").read_text("utf8"))["package"]["version"]
    if "-rc." not in version and kernel_revision is not None:
        raise ValueError("kernel suffix is limited to release candidates")
    if kernel_revision is not None:
        if kernel_revision < 1:
            raise ValueError("invalid kernel revision")
        version += f"-kernel{kernel_revision}"
    out = ROOT / "outputs" / f"AeroP3-{version}"
    archive = out.with_name(out.name + ".zip")
    checksum = archive.with_suffix(".zip.sha256")
    if any(p.exists() for p in (out, archive, checksum)):
        raise FileExistsError("a deliverable already exists")
    out.mkdir(parents=True)
    for name in ("README.md", "README.zh-CN.md", "GLOSSARY.md", "CHANGELOG.md", "SECURITY.md",
                 "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "LICENSE",
                 "docs/vpn.md", "docs/vpn-validation.md", "docs/architecture.md", "docs/adr/0004-p3.md", "docs/p3-wire.md",
                 "p3/Cargo.toml", "p3/README.md", "p3/kernel/Makefile", "p3/kernel/README.md",
                 "p3/kernel/aerop3.c", "p3/kernel/COPYING", "scripts/notice.py"):
        copy(ROOT / name, out / name)
    for pattern in ("src/*.rs", "src/*.ps1", "src/*.sh", "tests/*.rs", "examples/*.rs", "lab/*.sh", "lab/*.py"):
        for src in (ROOT / "p3").glob(pattern):
            copy(src, out / src.relative_to(ROOT))
    for platform, directory, ext in (
        ("windows-x64", target / "release", ".exe"),
        ("linux-x64", target / "x86_64-unknown-linux-musl/release", ""),
    ):
        for name in ("aerop3", "examples/aerop3-probe", "examples/kernel-ping"):
            src = directory / (name + ext)
            copy(src, out / platform / src.name)
            if not ext:
                (out / platform / src.name).chmod(0o755)
    for file in evidence.iterdir():
        if file.suffix not in {".log", ".json", ".md"}:
            raise ValueError("unexpected report")
        copy(file, out / "reports" / file.name)
    subprocess.run([sys.executable, "scripts/notice.py", out], cwd=ROOT, check=True)
    if json.loads((out / "licenses.json").read_text("utf8"))["missing_text"]:
        raise ValueError("missing notices")
    files = sorted(f for f in out.rglob("*") if f.is_file())
    hashes = {}
    for file in files:
        data = file.read_bytes()
        if any(word in data for word in (b"-----BEGIN PRIVATE KEY-----", b"-----BEGIN OPENSSH",
                                         b"-----BEGIN RSA PRIVATE KEY-----", b"hosts.local.toml")):
            raise ValueError(f"inspect {file.name}")
        hashes[file.relative_to(out).as_posix()] = sha(data)
    manifest = out / "SHA256SUMS"
    manifest.write_text("".join(f"{h}  {k}\n" for k, h in hashes.items()), encoding="ascii", newline="\n")
    with zipfile.ZipFile(archive, "x", zipfile.ZIP_DEFLATED) as z:
        for file in [*files, manifest]:
            rel = file.relative_to(out).as_posix()
            info = zipfile.ZipInfo(f"{out.name}/{rel}")
            info.create_system = 3
            executable = rel.startswith("linux-x64/") or rel.endswith(".sh")
            info.external_attr = (0o100755 if executable else 0o100644) << 16
            z.writestr(info, file.read_bytes(), compress_type=zipfile.ZIP_DEFLATED)
    with zipfile.ZipFile(archive) as z:
        if z.testzip() or any(sha(z.read(f"{out.name}/{k}")) != h for k, h in hashes.items()):
            raise ValueError("archive verification failed")
    checksum.write_text(f"{sha(archive.read_bytes())}  {archive.name}\n", encoding="ascii", newline="\n")
    print(archive.name, len(hashes), "files verified")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", type=Path)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--kernel-revision", type=int, help="suffix for kernel-only changes")
    args = parser.parse_args()
    assemble(args.target.resolve(), args.evidence.resolve(), args.kernel_revision)
