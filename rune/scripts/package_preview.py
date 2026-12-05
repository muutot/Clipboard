"""Stage a Rune preview release bundle for one platform (no installer / no signing).

This is the *local, verifiable* part of M6 packaging: given an already-built binary, it creates a
deterministic archive and a manifest that points at those bytes. Platform installers (NSIS, dmg
bundle, deb/rpm/AppImage), signing and the three-way mirror upload remain CI-only and are not
claimed here (see `dsh/rune-m6-ci-notes.md`).

Usage:
    python rune/scripts/package_preview.py <version> <target> <binary> <out-dir>

Example:
    python rune/scripts/package_preview.py 2.0.0-rune.1 windows-x86_64 \
        rune/target/release/clipboard-rune.exe rune/target/package
"""

import argparse
import os
import shutil
import sys
import zipfile

sys.path.insert(0, os.path.dirname(__file__))
from make_manifest import manifest_for, verify_generated  # noqa: E402

ASSET_NAMES = {
    "windows-x86_64": "clipboard-rune.exe",
    "macos-aarch64": "clipboard-rune",
    "linux-x86_64": "clipboard-rune",
}


def stage(version: str, target: str, binary: str, out_dir: str, base_url: str) -> str:
    if target not in ASSET_NAMES:
        raise ValueError(f"unsupported preview target: {target}")
    if not os.path.isfile(binary):
        raise ValueError(f"binary not found: {binary}")

    os.makedirs(out_dir, exist_ok=True)
    name = ASSET_NAMES[target]
    staged = os.path.join(out_dir, name)
    shutil.copy2(binary, staged)

    archive = os.path.join(out_dir, f"clipboard-rune-{version}-{target}.zip")
    # Fixed timestamps make the archive byte-reproducible, so CI can assert that rebuilding the
    # same commit yields the same SHA-256 (ADR-13: three mirrors carry identical bytes).
    fixed_time = (1980, 1, 1, 0, 0, 0)
    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as bundle:
        staged_info = zipfile.ZipInfo(name, date_time=fixed_time)
        staged_info.compress_type = zipfile.ZIP_DEFLATED
        staged_info.external_attr = 0o755 << 16
        with open(staged, "rb") as handle:
            bundle.writestr(staged_info, handle.read())

        readme = (
            f"Clipboard Desktop Rune preview {version} ({target}).\n"
            "Unzip and run the binary; this bundle is unsigned and is not an installer.\n"
        )
        readme_info = zipfile.ZipInfo("README.txt", date_time=fixed_time)
        readme_info.compress_type = zipfile.ZIP_DEFLATED
        bundle.writestr(readme_info, readme)

    # Default URL is a non-resolvable https placeholder for local verification; CI passes the real
    # release base URL. Bytes and SHA-256 are final either way and survive a URL-only rewrite.
    if not base_url.startswith("https://"):
        raise ValueError(f"asset base URL must be https: {base_url}")
    url = f"{base_url.rstrip('/')}/clipboard-rune-{version}-{target}.zip"
    manifest = manifest_for(version, "Rune preview build", [(target, url, archive)])
    verify_generated(manifest, [(target, url, archive)])
    manifest_path = os.path.join(out_dir, "latest.json")
    with open(manifest_path, "w", encoding="utf-8") as handle:
        import json

        json.dump(manifest, handle, ensure_ascii=False, indent=2)
        handle.write("\n")
    return manifest_path


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("version")
    parser.add_argument("target")
    parser.add_argument("binary")
    parser.add_argument("out_dir")
    parser.add_argument(
        "--base-url",
        default="https://example.invalid",
        help="https base URL for the published asset (CI passes the real release URL)",
    )
    args = parser.parse_args()
    path = stage(args.version, args.target, args.binary, args.out_dir, args.base_url)
    print(f"staged preview bundle and verified manifest: {path}")


if __name__ == "__main__":
    sys.exit(main())
