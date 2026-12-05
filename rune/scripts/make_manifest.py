"""Generate a Rune preview `latest.json` (ADR-10/13) from built assets.

The manifest shape is owned by `clipboard_core::update::Manifest`: version, prerelease, notes and
assets[{target,url,sha256,size_bytes}]. `validate()` requires https URLs, lowercase 64-hex
SHA-256 and unique targets, so this generator enforces the same rules locally before publishing.

Usage:
    python rune/scripts/make_manifest.py <version> <out.json> <asset> [<asset> ...]

where each asset is `target|url|path-to-file`.
"""

import argparse
import hashlib
import json
import os
import re
import sys

HEX64 = re.compile(r"[0-9a-f]{64}\Z")


def manifest_for(version: str, notes: str, assets: list[tuple[str, str, str]]) -> dict:
    if not re.fullmatch(r"\d+\.\d+\.\d+-rune\.\d+", version):
        raise ValueError(f"preview version must be 2.0.0-rune.N style: {version}")
    entries = []
    seen = set()
    for target, url, path in assets:
        if not target or target in seen:
            raise ValueError(f"empty or duplicate asset target: {target}")
        seen.add(target)
        if not url.startswith("https://"):
            raise ValueError(f"asset URL must be https: {url}")
        digest = hashlib.sha256(open(path, "rb").read()).hexdigest()
        if not HEX64.fullmatch(digest):
            raise ValueError(f"bad sha256 for {target}")
        entries.append(
            {
                "target": target,
                "url": url,
                "sha256": digest,
                "size_bytes": os.path.getsize(path),
            }
        )
    return {"version": version, "prerelease": True, "notes": notes, "assets": entries}


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("version")
    parser.add_argument("output")
    parser.add_argument("assets", nargs="+", help="target|https-url|file-path")
    args = parser.parse_args()
    parsed = []
    for item in args.assets:
        parts = item.split("|")
        if len(parts) != 3:
            raise SystemExit(f"asset must be target|url|path: {item}")
        parsed.append((parts[0], parts[1], parts[2]))
    manifest = manifest_for(args.version, "Rune preview build", parsed)
    with open(args.output, "w", encoding="utf-8") as handle:
        json.dump(manifest, handle, ensure_ascii=False, indent=2)
        handle.write("\n")
    print(f"wrote {args.output} with {len(manifest['assets'])} asset(s)")


if __name__ == "__main__":
    sys.exit(main())
