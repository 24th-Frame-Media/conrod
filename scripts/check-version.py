#!/usr/bin/env python3
"""python3 scripts/check-version.py [tag]   e.g. v1.0.0-beta.1

Cargo.toml's [workspace.package] version is the single source of truth.
Every crate inherits it (`version.workspace = true`). This fails if any
crate sets its own differing version, or if the optional release tag
differs from Cargo.toml. Port of the former check-version.mjs, trimmed to
what still exists: there is no tauri.conf.json or frontend/package.json
anymore.
"""
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent


def read(p):
    return (HERE / p).read_text(encoding="utf-8")


def main():
    m = re.search(r"^\[workspace\.package\][^[]*?^version\s*=\s*\"([^\"]+)\"",
                  read("Cargo.toml"), re.M | re.S)
    workspace = m[1] if m else None
    tag = sys.argv[1].lstrip("v") if len(sys.argv) > 1 else None

    versions = {"Cargo.toml [workspace.package]": workspace}
    if tag:
        versions["tag"] = tag

    for crate in sorted((HERE / "crates").iterdir()):
        manifest = f"crates/{crate.name}/Cargo.toml"
        if not crate.is_dir() or not (HERE / manifest).exists():
            continue
        text = read(manifest)
        section_m = re.search(r"^\[package\](.*?)(?=^\[|\Z)", text, re.M | re.S)
        section = section_m[1] if section_m else ""
        own_m = re.search(r"^version\s*=\s*\"([^\"]+)\"", section, re.M)
        inherits = bool(re.search(r"^version\.workspace\s*=\s*true", section, re.M))
        if own_m:
            versions[manifest] = own_m[1]
        elif not inherits:
            print(f"{manifest}: no version and not version.workspace = true", file=sys.stderr)
            sys.exit(1)

    print(versions)
    values = list(versions.values())
    if len(set(values)) != 1 or None in values:
        print("version mismatch", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
