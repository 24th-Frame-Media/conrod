#!/usr/bin/env python3
"""Generate THIRD-PARTY-NOTICES.txt from locked cargo metadata.

Strict and offline: the only input is a ``cargo metadata --locked
--format-version 1`` JSON file, normally produced by the caller with
``--filter-platform <target>`` after a real ``cargo build`` (so every crate
source is in the local Cargo cache). There is no fallback mode: a missing
or unreadable manifest, a missing crate source, an unreadable notice file,
or a licence path that escapes its crate directory (absolute ``license-file``
or a symlink pointing outside) fails the run instead of being papered over.

Only licence or notice files that actually exist in a crate's source tree
are copied, verbatim. Nothing is invented. For the few crates that publish
no licence file at all, this script falls back to checked-in copies under
third-party-notices/, each verified against the sha256 and the exact
upstream source revision (from the crate's .cargo_vcs_info.json) recorded
in third-party-notices/provenance.json; matching is by exact name and
version only. Anything else remains listed under "Uncovered"; the summary
never claims complete coverage. Output is deterministic: sorted packages,
deduplicated notice texts, no timestamps and no machine-specific paths.

Usage:
  cargo metadata --locked --format-version 1 --filter-platform TRIPLE > meta.json
  python3 scripts/gen-third-party-notices.py --metadata meta.json --out THIRD-PARTY-NOTICES.txt
"""

import argparse
import hashlib
import json
import sys
from pathlib import Path

NOTICE_PREFIXES = ("license", "licence", "copying", "notice", "unlicense", "unlicence")


def die(message):
    print(f"gen-third-party-notices: error: {message}", file=sys.stderr)
    sys.exit(1)


def inside_crate(crate_dir: Path, path: Path, what: str):
    """Resolved path must stay inside the resolved crate directory."""
    base = crate_dir.resolve()
    resolved = path.resolve()
    if not resolved.is_relative_to(base):
        die(f"{what} escapes its crate directory: {path.name}")
    return resolved


def collect_notice_files(crate_dir: Path, license_file_rel, pkg_id: str):
    """Existing licence/notice files in a crate dir: top level + LICENSES/."""
    found = []
    seen = set()
    for entry in sorted(crate_dir.iterdir(), key=lambda p: p.name):
        if (entry.is_file() or entry.is_symlink()) and entry.name.lower().startswith(NOTICE_PREFIXES):
            inside_crate(crate_dir, entry, f"{pkg_id}: notice file {entry.name}")
            found.append(entry)
            seen.add(entry.name)
    licenses_dir = crate_dir / "LICENSES"
    if licenses_dir.is_dir():
        for entry in sorted(licenses_dir.rglob("*"), key=lambda p: str(p)):
            if entry.is_file() or entry.is_symlink():
                inside_crate(crate_dir, entry, f"{pkg_id}: notice file {entry.name}")
                found.append(entry)
                seen.add(entry.relative_to(crate_dir).as_posix())
    if license_file_rel:
        rel = Path(license_file_rel)
        if rel.is_absolute():
            die(f"{pkg_id}: license-file is an absolute path: {license_file_rel}")
        target = crate_dir / rel
        inside_crate(crate_dir, target, f"{pkg_id}: license-file {license_file_rel}")
        if not target.is_file():
            die(f"{pkg_id}: declared license-file not found: {rel}")
        if rel.as_posix() not in seen:
            found.append(target)
    return found


def load_metadata(metadata_path: Path):
    try:
        data = json.loads(metadata_path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        die(f"cannot read cargo metadata {metadata_path}: {exc}")
    members = set(data.get("workspace_members", []))
    packages = []
    for pkg in data.get("packages", []):
        if pkg["id"] in members:
            continue
        manifest = Path(pkg["manifest_path"])
        if not manifest.is_file():
            die(f'package {pkg["name"]} {pkg["version"]}: manifest not found '
                f"(crate source missing from the Cargo cache; run cargo build first)")
        packages.append({
            "id": f'{pkg["name"]} {pkg["version"]}',
            "name": pkg["name"],
            "version": str(pkg["version"]),
            "expr": pkg.get("license"),
            "license_file": pkg.get("license_file"),
            "dir": manifest.parent,
        })
    if not packages:
        die("cargo metadata contains no third-party dependencies")
    return packages


def load_checked_in():
    """Verified upstream licence copies for crates that ship none in their
    published source. Layout next to this script: third-party-notices/
    provenance.json mapping "name version" -> {repository, revision,
    files: [{path, url, sha256}]}, and third-party-notices/texts/<sha256>
    holding each unique text verbatim. Matches exact package versions only.
    Missing provenance is a packaging error."""
    base = Path(__file__).resolve().parent / "third-party-notices"
    prov_path = base / "provenance.json"
    try:
        data = json.loads(prov_path.read_text(encoding="utf-8"))
        packages = data["packages"]
        if not isinstance(packages, dict) or not packages:
            raise ValueError("packages must be a non-empty object")
    except (OSError, ValueError, KeyError) as exc:
        die(f"cannot read checked-in provenance {prov_path}: {exc}")
    return packages, base


def checked_in_texts(entry, base: Path, pkg_id: str):
    """Yield (upstream path, verbatim bytes) for a provenance entry,
    verifying each stored text against its recorded sha256."""
    texts_dir = base / "texts"
    for f in entry["files"]:
        digest = f["sha256"]
        if len(digest) != 64 or any(c not in "0123456789abcdef" for c in digest):
            die(f"{pkg_id}: provenance sha256 is not a hex digest: {digest!r}")
        stored = inside_crate(base, texts_dir / digest, f"{pkg_id}: checked-in text")
        try:
            data = stored.read_bytes()
        except OSError as exc:
            die(f"{pkg_id}: checked-in text {digest} unreadable: {exc}")
        actual = hashlib.sha256(data).hexdigest()
        if actual != digest:
            die(f"{pkg_id}: checked-in text {digest} hash mismatch (got {actual})")
        yield f["path"], f["url"], data


def load_runtime(base: Path):
    """Checked-in notices for shipped non-Cargo runtime components, verified
    byte for byte against their recorded SHA-256 values. Missing or corrupt
    provenance fails packaging."""
    prov_path = base / "runtime.json"
    try:
        doc = json.loads(prov_path.read_text(encoding="utf-8"))
        components = doc["components"]
        if not isinstance(components, dict) or not components:
            raise ValueError("components must be a non-empty object")
    except (OSError, ValueError, KeyError) as exc:
        die(f"cannot read runtime notice provenance {prov_path}: {exc}")
    loaded = {}
    for name in sorted(components):
        files = components[name].get("files")
        if not isinstance(files, list) or not files:
            die(f"runtime component {name} has no notice files")
        rows = []
        for f in files:
            rel = f.get("path")
            url = f.get("url")
            digest = f.get("sha256")
            if not rel or not url or not isinstance(digest, str) or len(digest) != 64 or any(c not in "0123456789abcdef" for c in digest):
                die(f"runtime component {name} has an invalid notice entry")
            stored = inside_crate(base, base / "texts" / digest, f"{name}: runtime notice")
            try:
                data = stored.read_bytes()
            except OSError as exc:
                die(f"{name}: runtime notice {digest} unreadable: {exc}")
            actual = hashlib.sha256(data).hexdigest()
            if actual != digest:
                die(f"{name}: runtime notice {digest} hash mismatch (got {actual})")
            rows.append((rel, url, digest, data))
        loaded[name] = rows
    return loaded


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--out", required=True, help="output file path")
    ap.add_argument("--metadata", required=True,
                    help="cargo metadata JSON file (cargo metadata --locked "
                         "--format-version 1 [--filter-platform TRIPLE])")
    args = ap.parse_args(argv)

    packages = load_metadata(Path(args.metadata))
    packages.sort(key=lambda p: (p["name"], p["version"]))

    checked_in, checked_base = load_checked_in()
    runtime = load_runtime(checked_base)

    texts = {}  # sha256 -> {"data": bytes, "used_by": [pkg id], "names": set}
    index_lines = []
    uncovered = []
    supplemented = []  # (pkg id, provenance entry) filled from checked-in copies
    covered = 0
    for pkg in packages:
        rel_names = []
        local_files = collect_notice_files(pkg["dir"], pkg["license_file"], pkg["id"])
        if not local_files and pkg["id"] in checked_in:
            entry = checked_in[pkg["id"]]
            for upath, _url, data in checked_in_texts(entry, checked_base, pkg["id"]):
                rel_names.append(upath)
                digest = hashlib.sha256(data).hexdigest()
                slot = texts.setdefault(digest, {"data": data, "used_by": [], "names": set()})
                if pkg["id"] not in slot["used_by"]:
                    slot["used_by"].append(pkg["id"])
                slot["names"].add(upath)
            if rel_names:
                supplemented.append((pkg["id"], entry))
        for f in local_files:
            try:
                data = f.read_bytes()
            except OSError as exc:
                die(f'{pkg["id"]}: cannot read notice file {f.name}: {exc}')
            rel = f.relative_to(pkg["dir"]).as_posix() if f.is_relative_to(pkg["dir"]) else f.name
            rel_names.append(rel)
            digest = hashlib.sha256(data).hexdigest()
            entry = texts.setdefault(digest, {"data": data, "used_by": [], "names": set()})
            if pkg["id"] not in entry["used_by"]:
                entry["used_by"].append(pkg["id"])
            entry["names"].add(rel)
        if rel_names:
            covered += 1
        else:
            uncovered.append((pkg["id"], "no licence or notice file found in the crate source"))
        expr = pkg["expr"] or "no licence expression in manifest"
        files = ", ".join(sorted(set(rel_names))) or "none found"
        note = "" if rel_names else "  [uncovered]"
        index_lines.append(f'- {pkg["id"]} — {expr} — files: {files}{note}')

    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    try:
        fh = out.open("wb")
    except OSError as exc:
        die(f"cannot write {out}: {exc}")
    with fh:
        def w(text):
            fh.write(text.encode("utf-8"))

        w("Third-party licence notices for Conrod\n")
        w("=====================================\n\n")
        w("Conrod is licensed under AGPL-3.0-or-later (see LICENSE and NOTICE).\n")
        w("This file collects, verbatim, the licence and notice files found in\n")
        w("the sources of the third-party Rust dependencies locked for this\n")
        w("build, plus checked-in notices for shipped non-Cargo runtime\n")
        w("components. Generated by scripts/gen-third-party-notices.py from\n")
        w("locked cargo metadata and third-party-notices/runtime.json.\n\n")
        w("Coverage is not complete: packages under \"Uncovered\" had no licence\n")
        w("file in their crate source when this file was generated. Their\n")
        w("licence expressions (from each crate's manifest) are still listed\n")
        w("in the index. No licence text in this file was written by Conrod;\n")
        w("every text below is copied byte for byte from a crate source, or\n")
        w("from a checked-in copy verified against the exact upstream source\n")
        w("revision recorded in the provenance section.\n\n")
        runtime_files = sum(len(rows) for rows in runtime.values()) if runtime is not None else 0
        w(f"Summary: {len(packages)} packages, {covered} with notice text, "
          f"{len(uncovered)} uncovered, {len(texts)} unique notice texts, "
          f"{len(supplemented)} supplemented from checked-in upstream copies; "
          f"{len(runtime) if runtime is not None else 0} runtime components, "
          f"{runtime_files} runtime files.\n\n")
        w("Index (package version — licence expression — files copied)\n")
        w("-----------------------------------------------------------\n")
        for line in index_lines:
            w(line + "\n")
        w("\nUncovered\n---------\n")
        if uncovered:
            for pid, reason in uncovered:
                w(f"- {pid}: {reason}\n")
        else:
            w("- none\n")
        w("\nChecked-in upstream notices (provenance)\n")
        w("----------------------------------------\n")
        if supplemented:
            for pid, entry in supplemented:
                w(f'- {pid} — repository: {entry["repository"]} revision: {entry["revision"]}\n')
                if entry.get("crate_revision"):
                    w(f'  crate source revision: {entry["crate_revision"]}\n')
                if entry.get("note"):
                    w(f'  note: {entry["note"]}\n')
                for f in entry["files"]:
                    w(f'  - {f["path"]} sha256:{f["sha256"]} source: {f["url"]}\n')
        else:
            w("- none\n")
        if runtime is not None:
            w("\nAdditional runtime components (not Cargo crates)\n")
            w("-----------------------------------------------\n")
            w("The following notices cover non-Cargo components distributed with\n")
            w("built Conrod packages or linked into its runtime binaries. They are\n")
            w("checked in verbatim against the upstream tags recorded below.\n\n")
            for name in sorted(runtime):
                w(f"- {name}\n")
                for rel, url, digest, _data in runtime[name]:
                    w(f"  - {rel} sha256:{digest} source: {url}\n")
        w("\nNotice texts (each unique text once, verbatim)\n")
        w("------------------------------------------------\n")
        for digest in sorted(texts):
            entry = texts[digest]
            used = ", ".join(sorted(entry["used_by"]))
            names = ", ".join(sorted(entry["names"]))
            w(f"\n===== sha256:{digest} files: {names} used by: {used} =====\n")
            fh.write(entry["data"])
            if not entry["data"].endswith(b"\n"):
                fh.write(b"\n")
        if runtime is not None:
            w("\nRuntime notice texts (verbatim)\n")
            w("--------------------------------\n")
            for name in sorted(runtime):
                for rel, _url, digest, data in runtime[name]:
                    w(f"\n===== sha256:{digest} {name}: {rel} =====\n")
                    fh.write(data)
                    if not data.endswith(b"\n"):
                        fh.write(b"\n")
    print(f"wrote {out}: {len(packages)} packages, {covered} covered, "
          f"{len(uncovered)} uncovered, {len(supplemented)} supplemented "
          f"(cargo metadata, locked)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
