"""Verify ADR-13: GitHub / GitCode / CDN carry byte-identical latest.json and assets.

Local verification mode (no network, used by CI smoke tests):

    python rune/scripts/verify_hashes.py --assets-dir <dir> gh.json gitcode.json cdn.json

Each manifest argument is a local file (or an https URL, fetched read-only). `--assets-dir` is
where the matching asset files live for local verification; hashes and sizes are checked against
those bytes. With no `--assets-dir`, only manifest identity and schema are checked (the caller must
supply downloaded assets separately).

Exit status: 0 when every check passes, 1 otherwise. Never modifies any file.
"""

import argparse
import hashlib
import json
import os
import re
import sys
import urllib.error
import urllib.request

HEX64 = re.compile(r"[0-9a-f]{64}\Z")
# A manifest is a small JSON document; cap the response body so a broken or hostile
# endpoint cannot exhaust memory with an endless download (8 MiB).
MAX_MANIFEST_BYTES = 8 * 1024 * 1024
READ_CHUNK = 64 * 1024


def read_manifest(ref: str) -> bytes:
    """Read a local manifest or fetch an https one; raise ValueError on any failure."""
    try:
        if ref.startswith("https://"):
            with urllib.request.urlopen(ref, timeout=30) as response:
                chunks = []
                total = 0
                while True:
                    chunk = response.read(READ_CHUNK)
                    if not chunk:
                        break
                    total += len(chunk)
                    if total > MAX_MANIFEST_BYTES:
                        raise ValueError(
                            f"manifest response exceeds {MAX_MANIFEST_BYTES} bytes: {ref}"
                        )
                    chunks.append(chunk)
                return b"".join(chunks)
        with open(ref, "rb") as handle:
            return handle.read()
    except (OSError, ValueError, urllib.error.URLError) as error:
        raise ValueError(f"cannot read manifest {ref}: {error}") from error


def validate_manifest(raw: bytes, label: str, problems: list[str]) -> dict | None:
    try:
        manifest = json.loads(raw)
    except (ValueError, UnicodeDecodeError) as error:
        problems.append(f"{label}: invalid JSON: {error}")
        return None
    if not isinstance(manifest, dict):
        problems.append(f"{label}: top level is not an object")
        return None
    if not re.fullmatch(r"\d+\.\d+\.\d+-rune\.\d+", str(manifest.get("version", ""))):
        problems.append(f"{label}: bad preview version {manifest.get('version')!r}")
    if not isinstance(manifest.get("assets"), list) or not manifest["assets"]:
        problems.append(f"{label}: no assets")
        return manifest
    if not all(isinstance(asset, dict) for asset in manifest["assets"]):
        problems.append(f"{label}: assets contains a non-object entry")
        return manifest
    seen = set()
    for asset in manifest["assets"]:
        target = asset.get("target")
        if not target or target in seen:
            problems.append(f"{label}: empty/duplicate target {target!r}")
        seen.add(target)
        url = asset.get("url", "")
        if not str(url).startswith("https://"):
            problems.append(f"{label}: insecure asset URL for {target}: {url!r}")
        if not HEX64.fullmatch(str(asset.get("sha256", ""))):
            problems.append(f"{label}: bad sha256 for {target}")
        size = asset.get("size_bytes")
        if isinstance(size, bool) or not isinstance(size, int) or size < 0:
            problems.append(f"{label}: bad size_bytes for {target}")
    return manifest


def check_assets(manifest: dict, assets_dir: str, label: str, problems: list[str]) -> None:
    assets = manifest.get("assets")
    if not isinstance(assets, list):
        problems.append(f"{label}: no assets")
        return
    # Defensive guard: validate_manifest already rejects non-dict entries, but keep
    # this function safe if called directly with a malformed manifest. Skip asset
    # checks entirely in that case (validate_manifest records the problem).
    if not all(isinstance(asset, dict) for asset in assets):
        return
    for asset in assets:
        if "url" not in asset or not isinstance(asset.get("sha256"), str):
            problems.append(f"{label}: asset missing url or sha256")
            continue
        name = os.path.basename(str(asset["url"]).split("?")[0])
        path = os.path.join(assets_dir, name)
        if not os.path.isfile(path):
            problems.append(f"{label}: asset not found locally: {path}")
            continue
        with open(path, "rb") as handle:
            data = handle.read()
        digest = hashlib.sha256(data).hexdigest()
        if digest != asset["sha256"]:
            problems.append(f"{label}: {name} sha256 mismatch: {digest} != manifest {asset['sha256']}")
        if len(data) != asset["size_bytes"]:
            problems.append(f"{label}: {name} size {len(data)} != manifest {asset['size_bytes']}")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--assets-dir", help="directory with downloaded assets for local hash checks")
    parser.add_argument("manifests", nargs="+", help="local paths or https URLs to latest.json")
    args = parser.parse_args()

    problems: list[str] = []
    raws = []
    for index, ref in enumerate(args.manifests):
        label = f"manifest[{index}] {ref}"
        try:
            raw = read_manifest(ref)
        except ValueError as error:
            problems.append(f"{label}: {error}")
            continue
        raws.append(raw)
        manifest = validate_manifest(raw, label, problems)
        if args.assets_dir and manifest:
            check_assets(manifest, args.assets_dir, label, problems)

    if len(raws) > 1:
        first = raws[0]
        for index, raw in enumerate(raws[1:], start=1):
            if raw != first:
                problems.append(f"manifest[{index}] bytes differ from manifest[0] (ADR-13)")

    if problems:
        print("FAIL")
        for problem in problems:
            print(f"  - {problem}")
        return 1
    print(f"PASS: {len(raws)} manifest(s) identical and valid"
          + ("; assets verified" if args.assets_dir else "; asset hashes not checked (no --assets-dir)"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
