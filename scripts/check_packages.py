"""Native package checks and release assembly. No signing keys or release API access."""
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib


VERSION = tomllib.loads(Path("Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
RELEASE = Path("target/release").resolve()
BUNDLE = RELEASE / "bundle"
PLATFORMS = {
    "linux-x86_64": ("x86_64-unknown-linux-gnu", "Linux-x86_64", "amd64.AppImage", "amd64.deb"),
    "linux-aarch64": ("aarch64-unknown-linux-gnu", "Linux-arm64"),
    "windows-x86_64": ("x86_64-pc-windows-msvc", "Windows.exe", "x64-setup.exe"),
    "macos-aarch64": ("aarch64-apple-darwin", "Mac", "aarch64.dmg", "aarch64.app.tar.gz"),
}
UPDATES = {
    "windows-x86_64": "x64-setup.exe",
    "darwin-aarch64": "aarch64.app.tar.gz",
    "linux-x86_64": "amd64.AppImage",
    "linux-x86_64-appimage": "amd64.AppImage",
    "linux-x86_64-deb": "amd64.deb",
}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def names(platform):
    ext = ".exe" if platform.startswith("windows") else ""
    return [f"twyn-{VERSION}-{platform}{ext}",
            *(f"Twyn_{VERSION}_{suffix}" for suffix in PLATFORMS[platform][2:])]


def host(platform):
    rust = subprocess.check_output(["rustc", "-vV"], text=True)
    target = PLATFORMS[platform][0]
    require(f"host: {target}" in rust.splitlines(), f"Expected native Rust host {target}")
    print(platform, target, VERSION, os.environ["GITHUB_SHA"])


def tag():
    require(re.fullmatch(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?", VERSION), "Invalid version")
    require(os.environ["GITHUB_REF"] == f"refs/tags/v{VERSION}", "Select the workspace version tag")
    notes = Path("CHANGELOG.md").read_text("utf-8")
    sections = re.split(r"(?m)^## ", notes)
    matches = [s for s in sections[1:] if s.startswith(VERSION + "\n")]
    require(len(matches) == 1 and matches[0].split("\n", 1)[1].strip(), "Missing or duplicate notes")
    Path("notes.md").write_text("## " + matches[0], encoding="utf-8")
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as out:
        print(f"version={VERSION}", file=out)


def smoke(cli, desktop=None):
    cmd = [sys.executable, "scripts/smoke.py", "--cli", cli, "--version", VERSION]
    cmd += ["--desktop", desktop] if desktop else ["--terminal-only"]
    subprocess.run(cmd, check=True, timeout=150)


def inspect(platform, files, tmp):
    cli = files[0]
    if platform == "linux-aarch64":
        smoke(cli)
    elif platform == "linux-x86_64":
        _, image, deb = files
        for field, expected in (("Architecture", "amd64"), ("Version", VERSION)):
            value = subprocess.check_output(["dpkg-deb", "-f", deb, field], text=True)
            require(value.strip() == expected, f"Unexpected deb {field}: {value}")
        subprocess.run(["dpkg-deb", "-x", deb, tmp / "deb"], check=True)
        smoke(cli, tmp / "deb/usr/bin/twyn-desktop")
        subprocess.run([image, "--appimage-extract"], cwd=tmp, check=True,
                       stdout=subprocess.DEVNULL)
        root = tmp / "squashfs-root"
        require((root / "usr/bin/twyn-desktop").is_file(), "Missing AppImage desktop binary")
        smoke(cli, root / "AppRun")
    elif platform == "windows-x86_64":
        setup = files[1]
        subprocess.run(["7z", "t", setup], check=True)
        subprocess.run(["7z", "x", setup, f"-o{tmp}", "-y"], check=True)
        executable, = tmp.rglob("twyn-desktop.exe")
        with executable.open("rb") as pe:
            require(pe.read(2) == b"MZ", "Invalid Windows executable")
            pe.seek(60)
            pe.seek(int.from_bytes(pe.read(4), "little"))
            require(pe.read(6) == b"PE\0\0\x64\x86", "Expected x64 PE payload")
        smoke(cli, executable)
    else:
        _, dmg, archive = files
        mount = tmp / "volume"
        subprocess.run(["hdiutil", "verify", dmg], check=True)
        # This job mounts only its own freshly built Twyn image. Tauri embeds
        # the project's MIT license and hdiutil cancels on a closed stdin.
        config = json.loads(Path("desktop/tauri.conf.json").read_text("utf-8"))
        require(config["bundle"]["licenseFile"] == "../LICENSE"
                and Path("LICENSE").read_text("utf-8").startswith("MIT License\n"),
                "Review changed DMG license before mounting")
        mount.mkdir()
        subprocess.run(["hdiutil", "attach", "-readonly", "-nobrowse",
                        "-mountpoint", mount, dmg], input=b"Y\n", check=True, timeout=90)
        try:
            app = mount / "Twyn.app"
            info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
            require(info["CFBundleIdentifier"] == "chat.twyn.desktop", "Wrong macOS app")
            executable = app / "Contents/MacOS" / info["CFBundleExecutable"]
            subprocess.run(["lipo", executable, "-verify_arch", "arm64"], check=True)
            smoke(cli, executable)
            subprocess.run(["tar", "-czf", archive, "-C", mount, app.name], check=True,
                           env=dict(os.environ, COPYFILE_DISABLE="1"))
            subprocess.run(["tar", "-tzf", archive], check=True, stdout=subprocess.DEVNULL)
        finally:
            subprocess.run(["hdiutil", "detach", mount], check=True)


def stage(platform):
    host(platform)
    folder = Path("checked").resolve()
    folder.mkdir()
    files = [folder / name for name in names(platform)]
    shutil.copy2(RELEASE / ("twyn.exe" if os.name == "nt" else "twyn"), files[0])
    for dest in files[1:]:
        if not dest.name.endswith(".app.tar.gz"):
            source, = BUNDLE.rglob(dest.name)
            shutil.copy2(source, dest)
    with tempfile.TemporaryDirectory() as tmp:
        inspect(platform, files, Path(tmp))
    evidence = {"platform": platform, "revision": os.environ["GITHUB_SHA"], "version": VERSION,
                "sha256": {f.name: digest(f) for f in files}}
    print(json.dumps(evidence, indent=2))
    (folder / "evidence.json").write_text(json.dumps(evidence), encoding="utf-8")


def collect():
    tag()
    sha = os.environ["GITHUB_SHA"]
    prefix = f"checked-{sha}-{os.environ['GITHUB_RUN_ATTEMPT']}-"
    dest = Path("dist")
    dest.mkdir()
    for platform in PLATFORMS:
        folder = Path("inputs") / (prefix + platform)
        evidence = json.loads((folder / "evidence.json").read_text("utf-8"))
        expected = {"platform": platform, "revision": sha, "version": VERSION,
                    "sha256": {name: digest(folder / name) for name in names(platform)}}
        require(evidence == expected, f"Wrong revision, package set or digest for {platform}")
        for name in names(platform):
            shutil.copyfile(folder / name, dest / name)


def manifest():
    dest = Path("dist")
    base = f"https://github.com/{os.environ['GITHUB_REPOSITORY']}/releases/download/v{VERSION}"
    platforms = {}
    for key, suffix in UPDATES.items():
        name = f"Twyn_{VERSION}_{suffix}"
        signature = (dest / (name + ".sig")).read_text("utf-8").strip()
        require(signature and (dest / name).stat().st_size, f"Missing signed package: {name}")
        platforms[key] = {"url": f"{base}/{name}", "signature": signature}
    (dest / "latest.json").write_text(json.dumps({"version": VERSION, "platforms": platforms},
                                                indent=2), encoding="utf-8")
    for platform, details in PLATFORMS.items():
        alias = details[1]
        shutil.copyfile(dest / names(platform)[0], dest / ("Twyn-Terminal-" + alias))
    for suffix, alias in (("x64-setup.exe", "Windows.exe"), ("aarch64.dmg", "Mac.dmg"),
                          ("amd64.AppImage", "Linux.AppImage"), ("amd64.deb", "Linux.deb")):
        shutil.copyfile(dest / f"Twyn_{VERSION}_{suffix}", dest / ("Twyn-" + alias))


if __name__ == "__main__":
    {"host": host, "tag": tag, "stage": stage, "collect": collect,
     "manifest": manifest}[sys.argv[1]](*sys.argv[2:])
