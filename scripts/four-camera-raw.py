"""Verify the four-camera fixture set and exercise the desktop GPU export path."""
import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "tests/acceptance/four-camera-raw.json"
EXTRA_MANIFEST = MANIFEST.with_name("four-camera-extra-40.json")
DEFAULT_DIR = ROOT / "src/assets/test/four-camera"


def digest(path):
    sha = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            sha.update(chunk)
    return sha.hexdigest()


def verify(root, extra=False):
    manifest = EXTRA_MANIFEST if extra else MANIFEST
    samples = json.loads(manifest.read_text(encoding="utf-8"))["samples"]
    cameras = Counter(s["model"] for s in samples)
    if len(cameras) != 4 or set(cameras.values()) != {10 if extra else 16}:
        raise ValueError(f"Unexpected camera distribution: {cameras}")
    for key in ("id", "relativePath", "sha256"):
        if len(set(s[key] for s in samples)) != len(samples):
            raise ValueError("Duplicate " + key)
    for s in samples:
        if not s['id'].isascii() or not s['id'].replace('_', '').replace('-', '').isalnum():
            raise ValueError('Unsafe sample id')
        path = (root / s["relativePath"]).resolve()
        path.relative_to(root)
        if not path.is_file() or path.stat().st_size != s["byteSize"] or digest(path) != s["sha256"]:
            raise ValueError(f"Missing or modified RAW: {path}")
    print("Verified SHA-256:", dict(cameras), flush=True)
    return samples


def export(args, samples):
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    target = out / "tiff"
    target.mkdir(exist_ok=True)
    binary = args.binary.resolve()
    params = {} if args.fresh else {"processVersion": 2, "toneMapper": "basic", "cameraProfile": "standard"}
    if args.adjustments:
        params.update(json.loads(args.adjustments.read_text(encoding="utf-8")))
    config = {"binarySha256": digest(binary), "settings": params, "space": "srgb", "depth": 16}
    config_path = out / "run.json"
    if config_path.exists() and json.loads(config_path.read_text()) != config:
        raise ValueError("Different binary or adjustments. Select a new --out directory.")
    config_path.write_text(json.dumps(config, indent=2))
    settings = out / "settings.json"
    settings.write_text(json.dumps(params))
    # Interleave cameras to surface decoder incompatibilities early.
    ordered = sorted(samples, key=lambda s: s["model"])
    per_camera = len(samples) // 4
    ordered = [ordered[j + i * per_camera] for j in range(per_camera) for i in range(4)]
    selected = [s for s in ordered if not args.only or s["id"] in args.only]
    if args.only and len(set(args.only)) != len(selected):
        raise ValueError("Unknown sample ID in --only")
    failures = []
    with tempfile.TemporaryDirectory(dir=out) as home:
        env = dict(os.environ)
        for key in ("HOME", "CFFIXED_USER_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
                    "XDG_CACHE_HOME", "APPDATA", "LOCALAPPDATA"):
            env[key] = home
        for i, s in enumerate(selected, 1):
            stem = s["id"]
            raw = args.root / s["relativePath"]
            dest = target / (stem + ".tiff")
            record = target / (stem + ".json")
            if args.resume and dest.exists() and record.exists():
                previous = json.loads(record.read_text())
                if previous["source"] == s["sha256"] and previous["output"] == digest(dest):
                    continue
            if dest.exists() and not args.resume:
                raise FileExistsError(f'{dest} already exists. Use --resume or a new --out.')
            cmd = [str(binary), "export", str(raw), "--output", str(dest),
                   "--format", "tiff", "--color-space", "srgb", "--adjustments", str(settings)]
            start = time.monotonic()
            try:
                proc = subprocess.run(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                      timeout=180, check=False)
                (target / (stem + ".log")).write_bytes(proc.stdout)
                seconds = round(time.monotonic() - start, 3)
                if proc.returncode or not dest.is_file() or dest.stat().st_size < 1024:
                    raise RuntimeError(f"exit {proc.returncode}, see {stem}.log")
                record.write_text(json.dumps({"seconds": seconds, "source": s["sha256"],
                                              "output": digest(dest)}))
                print(f"{i}/{len(selected)} {stem} {seconds}s", flush=True)
            except (OSError, RuntimeError, subprocess.TimeoutExpired) as err:
                failures.append(stem)
                print(f"FAILED {stem}: {err}", flush=True)
    if failures:
        raise SystemExit(f"Failed {len(failures)}: {failures}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--extra", action="store_true", help="Use the 40 independent samples under --root")
    parser.add_argument("--root", type=Path, default=Path(os.getenv("RAW_EDITOR_FOUR_CAMERA_DIR", DEFAULT_DIR)))
    parser.add_argument("--binary", type=Path, default=ROOT / "src-tauri/target/debug/raw-editor")
    parser.add_argument("--out", type=Path, help="Export to this directory. Omit to verify only.")
    parser.add_argument("--resume", action="store_true")
    parser.add_argument("--only", nargs="+", help="Manifest IDs for a subset")
    parser.add_argument("--adjustments", type=Path,
                        help="JSON overrides applied to the selected baseline")
    parser.add_argument("--fresh", action="store_true",
                        help="Start from the app defaults before applying overrides (otherwise use the fixed V2 baseline)")
    args = parser.parse_args()
    args.root = args.root.resolve()
    samples = verify(args.root, args.extra)
    if args.out:
        export(args, samples)


if __name__ == "__main__":
    main()
