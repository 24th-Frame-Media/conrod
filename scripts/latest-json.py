#!/usr/bin/env python3
"""Build the updater manifest for one Windows NSIS release, for both clients.

The old Tauri updater looked up `{os}-{arch}-{installer}` first and
`{os}-{arch}` second, so both keys carry the same signature and URL.
cargo-packager's updater (the Slint build) reads `{os}-{arch}` and requires
a `format` — manifests without it are an error in that client, so every
entry carries it. The signature is minisign over the installer bytes, so
renaming the installer for humans is fine.

Usage: python3 scripts/latest-json.py <version> <installer.sig> <installer-url> <out.json> [notes]

Port of the former latest-json.mjs.
"""
import datetime
import json
import sys
from pathlib import Path


def main():
    if len(sys.argv) < 5:
        print("usage: python3 scripts/latest-json.py <version> <sig> <url> <out.json> [notes]",
              file=sys.stderr)
        sys.exit(2)
    _, version, sig_path, url, out = sys.argv[:5]
    notes = sys.argv[5] if len(sys.argv) > 5 else ""
    signature = Path(sig_path).read_text(encoding="utf-8").strip()
    if not signature:
        print(f"{sig_path} is empty: the build was not signed", file=sys.stderr)
        sys.exit(1)
    platform = {"signature": signature, "url": url, "format": "nsis"}
    manifest = {
        "version": version,
        "notes": notes or "See the release notes on GitHub.",
        "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "platforms": {
            "windows-x86_64-nsis": platform,
            "windows-x86_64": platform,
        },
    }
    Path(out).write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"wrote {out} for {version}")


if __name__ == "__main__":
    main()
