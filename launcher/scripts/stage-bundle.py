#!/usr/bin/env python3
"""Stages what the release launcher bundles (launcher/src-tauri/src/bundled.rs reads it at start):

- the engine program from the release's engine zip of the same platform, as the Tauri sidecar
  `src-tauri/sidecar/avenue-<rust target>[.exe]`, and its description `src-tauri/bundled/engine.json`
  (version, platform, and the SHA-256 except on macOS);
- the official mods pinned in `bundled-mods.json`, downloaded from the registry into `src-tauri/bundled/mods/`
  with a copy of the pins; a package whose SHA-256 (or the registry's X-Avenue-SHA256) is not the pinned one stops
  the release.

Usage: stage-bundle.py --engine-zip avenue-0.0.2-macos-aarch64.zip --platform macos-aarch64 --target aarch64-apple-darwin
"""

import argparse
import hashlib
import json
import pathlib
import re
import shutil
import sys
import urllib.request
import zipfile

HERE = pathlib.Path(__file__).resolve().parent.parent  # launcher/
TAURI = HERE / "src-tauri"


def fail(msg: str) -> None:
    print(f"stage-bundle: {msg}", file=sys.stderr)
    sys.exit(1)


def stage_engine(zip_path: pathlib.Path, platform: str, target: str) -> None:
    m = re.fullmatch(rf"avenue-(\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.+-]+)?)-{re.escape(platform)}\.zip", zip_path.name)
    if not m:
        fail(f"{zip_path.name} is not avenue-<version>-{platform}.zip")
    version = m.group(1)
    windows = platform.startswith("windows")
    exe = "avenue.exe" if windows else "avenue"
    with zipfile.ZipFile(zip_path) as z:
        try:
            data = z.read(exe)
        except KeyError:
            fail(f"{zip_path.name} has no {exe} at its root")
    sidecar = TAURI / "sidecar" / (f"avenue-{target}" + (".exe" if windows else ""))
    sidecar.parent.mkdir(parents=True, exist_ok=True)
    sidecar.write_bytes(data)
    sidecar.chmod(0o755)
    info = {"version": version, "target": platform}
    # On macOS Tauri signs the sidecar again when it bundles it, which changes its bytes: the app's signature seals
    # it there, so no digest is recorded (the launcher would refuse its own engine).
    if not platform.startswith("macos"):
        info["sha256"] = hashlib.sha256(data).hexdigest()
    out = TAURI / "bundled" / "engine.json"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(info, indent=2) + "\n")
    print(f"engine {version} ({platform}) -> {sidecar.relative_to(HERE)}, {len(data)} bytes, sha256 {info.get('sha256', '(sealed by the app signature)')}")


def stage_mods() -> None:
    pins_path = HERE / "bundled-mods.json"
    pins = json.loads(pins_path.read_text())
    if pins.get("format") != 1 or not str(pins.get("registry", "")).startswith("https://"):
        fail("bundled-mods.json: unknown format or a registry that is not https")
    dest = TAURI / "bundled" / "mods"
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    base = pins["registry"].rstrip("/")
    for p in pins["mods"]:
        url = f"{base}/api/v1/mods/{p['slug']}/versions/{p['version']}/download"
        req = urllib.request.Request(url, headers={"User-Agent": "avenue-release"})
        with urllib.request.urlopen(req, timeout=60) as r:
            data = r.read()
            header = r.headers.get("X-Avenue-SHA256")
        digest = hashlib.sha256(data).hexdigest()
        if digest != p["sha256"].lower() or (header and header.strip().lower() != digest):
            fail(f"{p['id']} {p['version']}: SHA-256 {digest} (registry says {header}), pinned {p['sha256']}")
        name = f"{p['slug']}-{p['version']}.citymod"
        (dest / name).write_bytes(data)
        print(f"mod {p['id']} {p['version']} -> bundled/mods/{name}, sha256 {digest}")
    shutil.copyfile(pins_path, dest / "bundled-mods.json")


def main() -> None:
    a = argparse.ArgumentParser()
    a.add_argument("--engine-zip", type=pathlib.Path, required=True)
    a.add_argument("--platform", required=True, help="the engine's platform, e.g. macos-aarch64 (updates::target())")
    a.add_argument("--target", required=True, help="the Rust target triple of the launcher build")
    args = a.parse_args()
    stage_engine(args.engine_zip, args.platform, args.target)
    stage_mods()


if __name__ == "__main__":
    main()
