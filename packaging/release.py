"""Build and validate the portable GitHub release assets."""

import argparse
from collections import defaultdict
import gzip
import hashlib
import io
import json
from pathlib import Path
import re
import shutil
import stat
import struct
import subprocess
import tarfile
import tempfile
import tomllib
import zipfile


ROOT = Path(__file__).resolve().parents[1]
PRODUCT = "WatchWiz"
BINARY = "watchwiz"
TARGETS = (
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
)
INSTALLERS = ("install.ps1", "install.sh")
CHECKSUMS = "SHA256SUMS"
NOTICES = "THIRD_PARTY_NOTICES.md"
RUST_COPYRIGHT = "RUST-COPYRIGHT.html"
LICENSE_FILES = {"LICENSE", NOTICES, RUST_COPYRIGHT}
OBJC2_SOURCE = "https://github.com/madsmtm/objc2"
OBJC2_REVISION = "7b1abfd750a2cacaea71d6a56ecfb83cb7de560b"
OBJC2_FRAMEWORKS = {("objc2-core-foundation", "0.3.2"), ("objc2-core-services", "0.3.2")}


def manifest_version():
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        package = tomllib.load(manifest)["package"]
    version = package["version"]
    if package["name"] != BINARY or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError(f"Cargo.toml must declare {BINARY} and a stable MAJOR.MINOR.PATCH version")
    return version


def binary_name(target):
    return f"{BINARY}.exe" if "-windows-" in target else BINARY


def asset_name(version, target):
    extension = "zip" if "-windows-" in target else "tar.gz"
    return f"{BINARY}-{version}-{target}.{extension}"


def asset_names(version):
    return {asset_name(version, target) for target in TARGETS} | set(INSTALLERS) | {CHECKSUMS}


def dependency_license_files(package):
    folder = Path(package["manifest_path"]).resolve().parent
    paths = set()
    if package.get("license_file"):
        paths.add((folder / package["license_file"]).resolve(strict=True))
    prefixes = ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE")
    for path in folder.iterdir():
        if path.is_file() and path.name.upper().startswith(prefixes):
            paths.add(path.resolve(strict=True))
        if path.is_dir() and path.name.upper() == "LICENSES":
            paths.update(file.resolve(strict=True) for file in path.rglob("*") if file.is_file())
    if any(not path.is_relative_to(folder) for path in paths):
        raise ValueError(f"License path outside crate: {package['name']}")
    return paths


def dependency_notices(target):
    output = subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target], cwd=ROOT,
    )
    metadata = json.loads(output)
    resolved = {node["id"] for node in metadata["resolve"]["nodes"]}
    packages = sorted(metadata["packages"], key=lambda package: (package["name"], package["version"]))
    lines = [f"# {PRODUCT} third-party notices", "", f"Locked Rust dependencies for `{target}`.",
             f"Rust standard library notices are included in `{RUST_COPYRIGHT}`.", ""]
    attributions = defaultdict(list)
    for package in packages:
        if package["id"] not in resolved or package["id"] == metadata["resolve"]["root"]:
            continue
        name, version = package["name"], package["version"]
        if package["source"] != "registry+https://github.com/rust-lang/crates.io-index":
            raise ValueError(f"Expected a public crates.io dependency: {name} {version}")
        texts = {path.read_text(encoding="utf-8-sig", errors="replace").strip()
                 for path in dependency_license_files(package)}
        texts.discard("")
        license_name = package["license"] or "See license text below"
        if not texts and (name, version) in OBJC2_FRAMEWORKS and package["repository"] == OBJC2_SOURCE:
            # These framework crates link to their repository's root license, which the crate omits.
            crate = Path(package["manifest_path"]).parent
            vcs = json.loads((crate / ".cargo_vcs_info.json").read_text(encoding="utf-8"))
            if vcs["git"]["sha1"] != OBJC2_REVISION or package["license"] != "Zlib OR Apache-2.0 OR MIT":
                raise ValueError(f"Upstream license or source revision changed: {name} {version}")
            upstream_notice = ROOT / "packaging/licenses" / f"objc2-{OBJC2_REVISION}.md"
            texts = {upstream_notice.read_text(encoding="utf-8").strip(), (ROOT / "LICENSE").read_text(encoding="utf-8").strip()}
            license_name = f"Apache-2.0, selected from the [upstream options]({OBJC2_SOURCE}/blob/{OBJC2_REVISION}/LICENSE.md)"
        if not texts:
            raise ValueError(f"Missing upstream license text: {name} {version}")
        label = f"{name} {version}"
        lines.append(f"- [{label}](https://crates.io/crates/{name}/{version}) · {license_name}")
        for license_text in texts:
            attributions[license_text].append(label)
    for license_text, labels in sorted(attributions.items(), key=lambda item: (item[1], item[0])):
        lines.extend(["", "### " + ", ".join(labels), "", license_text, ""])
    return "\n".join(lines).encode("utf-8")


def check_architecture(binary, target):
    if "-windows-" in target:
        if len(binary) < 64 or not binary.startswith(b"MZ"):
            raise ValueError(f"Expected a Windows executable for {target}")
        offset = struct.unpack_from("<I", binary, 60)[0]
        compatible = binary[offset:offset + 6] == b"PE\0\0\x64\x86"
    elif "-linux-" in target:
        compatible = binary.startswith(b"\x7fELF\x02\x01") and binary[18:20] == b"\x3e\x00"
    else:
        cpu = 0x0100000C if target.startswith("aarch64-") else 0x01000007
        compatible = binary.startswith(struct.pack("<II", 0xFEEDFACF, cpu))
    if not compatible:
        raise ValueError(f"Executable architecture does not match {target}")


def pack(target, binary, out):
    executable = binary.read_bytes()
    check_architecture(executable, target)
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True, cwd=ROOT).strip())
    payload = {
        binary_name(target): (executable, 0o755),
        "LICENSE": ((ROOT / "LICENSE").read_bytes(), 0o644),
        NOTICES: (dependency_notices(target), 0o644),
        RUST_COPYRIGHT: ((sysroot / "share/doc/rust/COPYRIGHT-library.html").read_bytes(), 0o644),
    }
    out.mkdir(parents=True, exist_ok=True)
    path = out / asset_name(manifest_version(), target)
    if path.suffix == ".zip":
        with zipfile.ZipFile(path, "w") as archive:
            for name, (body, mode) in payload.items():
                member = zipfile.ZipInfo(name)
                member.create_system = 3
                member.external_attr = (stat.S_IFREG | mode) << 16
                archive.writestr(member, body, compress_type=zipfile.ZIP_DEFLATED)
    else:
        with path.open("wb") as stream, gzip.GzipFile(fileobj=stream, mode="wb", mtime=0) as compressed:
            with tarfile.open(fileobj=compressed, mode="w", format=tarfile.USTAR_FORMAT) as archive:
                for name, (body, mode) in payload.items():
                    member = tarfile.TarInfo(name)
                    member.size = len(body)
                    member.mode = mode
                    archive.addfile(member, io.BytesIO(body))
    return path


def require_entries(names, expected, path):
    if set(names) != expected or len(names) != len(expected):
        raise ValueError(f"Unexpected entries in {path.name}: {names}")


def checked_contents(path, target):
    executable = binary_name(target)
    expected_names = LICENSE_FILES | {executable}
    if path.suffix == ".zip":
        with zipfile.ZipFile(path) as archive:
            entries = archive.infolist()
            require_entries([entry.filename for entry in entries], expected_names, path)
            if any(not stat.S_ISREG(entry.external_attr >> 16) for entry in entries):
                raise ValueError(f"Non-file entry in {path.name}")
            contents = {entry.filename: archive.read(entry) for entry in entries}
    else:
        with tarfile.open(path, "r:gz") as archive:
            entries = archive.getmembers()
            require_entries([entry.name for entry in entries], expected_names, path)
            if any(not entry.isfile() for entry in entries) or archive.getmember(executable).mode != 0o755:
                raise ValueError(f"Invalid file type or executable mode in {path.name}")
            contents = {entry.name: archive.extractfile(entry).read() for entry in entries}
    check_architecture(contents[executable], target)
    expected_license = (ROOT / "LICENSE").read_bytes().replace(b"\r\n", b"\n")
    if any(not body for body in contents.values()) or contents["LICENSE"].replace(b"\r\n", b"\n") != expected_license:
        raise ValueError(f"Empty file or incorrect project license in {path.name}")
    return contents


def smoke(path, target):
    executable = binary_name(target)
    contents = checked_contents(path, target)
    with tempfile.TemporaryDirectory(prefix=f"{BINARY}-package-") as temp:
        binary = Path(temp) / executable
        binary.write_bytes(contents[executable])
        binary.chmod(0o755)
        version = subprocess.check_output([str(binary), "--version"], text=True).strip()
        if version != f"{BINARY} {manifest_version()}":
            raise ValueError(f"Unexpected packaged binary version: {version!r}")
        subprocess.run([str(binary), "--help"], stdout=subprocess.DEVNULL, check=True)


def sha256sum(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def checksum_manifest(digests):
    return "".join(f"{digest}  {name}\n" for name, digest in sorted(digests.items())).encode("ascii")


def assemble(dist):
    version = manifest_version()
    archives = {asset_name(version, target): target for target in TARGETS}
    files = list(dist.iterdir())
    if {path.name for path in files} != archives.keys() or any(path.is_symlink() or not path.is_file() for path in files):
        raise ValueError("Expected exactly the four native archives")
    for name, target in archives.items():
        checked_contents(dist / name, target)
    for name in INSTALLERS:
        shutil.copyfile(ROOT / "scripts" / name, dist / name)
    digests = {name: sha256sum(dist / name) for name in asset_names(version) - {CHECKSUMS}}
    (dist / CHECKSUMS).write_bytes(checksum_manifest(digests))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    version = commands.add_parser("version")
    version.add_argument("--tag", help="Require this release tag to match Cargo.toml")
    build = commands.add_parser("pack")
    build.add_argument("--target", required=True, choices=TARGETS)
    build.add_argument("--binary", required=True, type=Path)
    build.add_argument("--out", required=True, type=Path)
    verify = commands.add_parser("smoke")
    verify.add_argument("--target", required=True, choices=TARGETS)
    verify.add_argument("archive", type=Path)
    assemble_command = commands.add_parser("assemble")
    assemble_command.add_argument("dist", type=Path)
    args = parser.parse_args()
    if args.command == "version":
        current = manifest_version()
        if args.tag and args.tag != "v" + current:
            parser.error(f"Release tag {args.tag!r} does not match Cargo version {current}")
        print(current)
    elif args.command == "pack":
        print(pack(args.target, args.binary, args.out).as_posix())
    elif args.command == "smoke":
        smoke(args.archive, args.target)
    else:
        assemble(args.dist)


if __name__ == "__main__":
    main()
