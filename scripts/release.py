#!/usr/bin/env python3
"""python3 scripts/release.py --beta|--patch|--minor|--major|--set X.Y.Z [--tag]
python3 scripts/release.py --selftest

Bumps the workspace version (the single source of truth, see
check-version.py), refreshes Cargo.lock, and re-checks. With --tag,
regenerates CHANGELOG.md and crates/conrod-ui/data/whats-new.json for the
new version (release-notes.py --release), then commits and tags the
release (never pushes). Port of the former release.mjs.
"""
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
CARGO_TOML = HERE / "Cargo.toml"


def parse(version):
    m = re.match(r"^(\d+)\.(\d+)\.(\d+)(?:-(.+))?$", version)
    if not m:
        raise ValueError(f"not a version: {version}")
    return {"major": int(m[1]), "minor": int(m[2]), "patch": int(m[3]), "pre": m[4]}


def fmt(v):
    return f"{v['major']}.{v['minor']}.{v['patch']}" + (f"-{v['pre']}" if v["pre"] else "")


def bump(version, kind):
    """The core bump logic, pure so --selftest can exercise it."""
    v = parse(version)
    if kind == "beta":
        m = re.match(r"^beta\.(\d+)$", v["pre"] or "")
        if m:
            return fmt({**v, "pre": f"beta.{int(m[1]) + 1}"})
        return fmt({**v, "patch": v["patch"] + 1, "pre": "beta.1"})
    if kind in ("patch", "minor", "major"):
        # A prerelease is released as-is: dropping "-beta.N" IS the bump.
        if v["pre"]:
            return fmt({**v, "pre": None})
        if kind == "patch":
            return fmt({**v, "patch": v["patch"] + 1})
        if kind == "minor":
            return fmt({**v, "minor": v["minor"] + 1, "patch": 0})
        return fmt({**v, "major": v["major"] + 1, "minor": 0, "patch": 0})
    raise ValueError(f"unknown bump kind: {kind}")


def selftest():
    cases = [
        (("1.0.0-beta.5", "beta"), "1.0.0-beta.6"),
        (("1.0.0", "beta"), "1.0.1-beta.1"),
        (("1.0.0-beta.6", "patch"), "1.0.0"),
        (("1.0.0-beta.6", "minor"), "1.0.0"),
        (("1.0.0-beta.6", "major"), "1.0.0"),
        (("1.0.0", "patch"), "1.0.1"),
        (("1.0.0", "minor"), "1.1.0"),
        (("1.2.3", "major"), "2.0.0"),
    ]
    for args, want in cases:
        got = bump(*args)
        if got != want:
            raise ValueError(f"bump({args}) = {got}, want {want}")
    print(f"selftest ok ({len(cases)} cases)")


def current_version():
    m = re.search(r"^\[workspace\.package\][^[]*?^version\s*=\s*\"([^\"]+)\"",
                  CARGO_TOML.read_text(encoding="utf-8"), re.M | re.S)
    return m[1] if m else None


def write_version(nxt):
    text = CARGO_TOML.read_text(encoding="utf-8")
    updated, n = re.subn(r"(^\[workspace\.package\][^[]*?^version\s*=\s*\")[^\"]+(\")",
                         rf"\g<1>{nxt}\g<2>", text, count=1, flags=re.M | re.S)
    if n == 0 or updated == text:
        raise ValueError("could not find [workspace.package] version in Cargo.toml")
    CARGO_TOML.write_text(updated, encoding="utf-8")


def run(*args):
    subprocess.run(args, cwd=HERE, check=True)


def main():
    args = sys.argv[1:]
    if "--selftest" in args:
        return selftest()

    tag = "--tag" in args
    set_idx = args.index("--set") if "--set" in args else -1
    kind = next((k for k in ("beta", "patch", "minor", "major") if f"--{k}" in args), None)

    if tag:
        dirty = subprocess.run(["git", "status", "--porcelain"], cwd=HERE,
                               capture_output=True, text=True, check=True).stdout
        if dirty.strip():
            print("working tree is dirty; commit or stash before --tag", file=sys.stderr)
            sys.exit(1)

    current = current_version()
    if not current:
        raise ValueError("could not read current workspace version")

    if set_idx != -1:
        if set_idx + 1 >= len(args):
            print("--set requires a version, e.g. --set 1.0.0", file=sys.stderr)
            sys.exit(1)
        nxt = args[set_idx + 1]
        parse(nxt)
    elif kind:
        nxt = bump(current, kind)
    else:
        print("usage: python3 scripts/release.py --beta|--patch|--minor|--major|--set X.Y.Z [--tag]",
              file=sys.stderr)
        sys.exit(1)

    print(f"{current} -> {nxt}")
    write_version(nxt)
    run("cargo", "update", "-w")
    run(sys.executable, "scripts/check-version.py")

    if tag:
        run(sys.executable, "scripts/release-notes.py", "--all", "--write", "--release", nxt)
        run("git", "add", "CHANGELOG.md", "crates/conrod-ui/data/whats-new.json")
        run("git", "commit", "-a", "-m", f"chore: release v{nxt}")
        run("git", "tag", "-a", f"v{nxt}", "-m", f"Conrod v{nxt}")
        print(f"\nTagged v{nxt}. To publish: git push origin main v{nxt}")


if __name__ == "__main__":
    main()
