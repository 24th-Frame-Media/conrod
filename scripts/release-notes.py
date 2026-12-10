#!/usr/bin/env python3
"""Release notes from git history: what a photographer would want to know,
grouped as New, Improved and Fixed.

  python3 scripts/release-notes.py --unreleased
  python3 scripts/release-notes.py --version 1.0.0-beta.9
  python3 scripts/release-notes.py --from v1.0.0-beta.7 --to v1.0.0-beta.8
  python3 scripts/release-notes.py --all
  python3 scripts/release-notes.py --all --write   # CHANGELOG.md + crates/conrod-ui/data/whats-new.json
  python3 scripts/release-notes.py --all --write --release 1.0.0-beta.9
  python3 scripts/release-notes.py --audit [--from ref]

Options: --body <file>, --json <file>, --date YYYY-MM-DD,
--since <tag> (default v0.6.0).

Only user-facing commits are kept (see release-notes-lib.py). Port of the
former release-notes.mjs.
"""
import datetime
import json
import subprocess
import sys
from pathlib import Path

# The lib file keeps its hyphenated name; import it by path.
import importlib.util  # noqa: E402

_spec = importlib.util.spec_from_file_location(
    "release_notes_lib", Path(__file__).resolve().parent / "release-notes-lib.py"
)
_lib = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_lib)
app_entries = _lib.app_entries
build_entry = _lib.build_entry
compare_versions = _lib.compare_versions
previous_tag = _lib.previous_tag
release_tags = _lib.release_tags
render_changelog = _lib.render_changelog
render_release_body = _lib.render_release_body
unreviewed = _lib.unreviewed

ROOT = Path(__file__).resolve().parent.parent
REPO_URL = "https://github.com/24th-Frame-Media/conrod"
FIRST_TAG = "v0.6.0"

ARGS = sys.argv[1:]


def flag(name):
    return ARGS[ARGS.index(name) + 1] if name in ARGS else None


def has(name):
    return name in ARGS


def usage(message=None):
    if message:
        print(message + "\n", file=sys.stderr)
    print(
        "usage: python3 scripts/release-notes.py --unreleased | --version <v> | "
        "--from <ref> --to <ref> | --all [--write] [--release <v>] | --audit\n"
        "       [--body <file>] [--json <file>] [--date YYYY-MM-DD] [--since <tag>]",
        file=sys.stderr,
    )
    sys.exit(1)


def git(*a):
    return subprocess.run(
        ["git", "-c", "core.quotepath=off", *a],
        cwd=ROOT, capture_output=True, text=True, check=True,
    ).stdout.strip()


def try_git(*a):
    try:
        return git(*a)
    except Exception:
        return None


_overrides_file = ROOT / "scripts" / "release-notes.overrides.json"
OVERRIDES = json.loads(_overrides_file.read_text(encoding="utf-8")) if _overrides_file.exists() else {}


def today():
    return datetime.date.today().isoformat()


def all_tags():
    return release_tags([t for t in git("tag", "--list", "v*").split("\n") if t])


def tag_date(tag):
    return git("log", "-1", "--format=%cs", f"{tag}^{{commit}}")


def commits_between(frm, to):
    sep, field = "\x1e", "\x1f"
    spec = f"{frm}..{to}" if frm else to
    out = git("log", "--no-merges", "--reverse", f"--format=%H{field}%s{field}%b{sep}", spec)
    commits = []
    for chunk in out.split(sep):
        chunk = chunk.strip()
        if not chunk:
            continue
        parts = chunk.split(field)
        commits.append({"hash": parts[0], "subject": parts[1] if len(parts) > 1 else "",
                        "body": parts[2] if len(parts) > 2 else ""})
    return commits


def write(file, content):
    file = Path(file)
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text(content if content.endswith("\n") else content + "\n", encoding="utf-8")


def entry_for(version, frm, to, date):
    commits = commits_between(frm, to)
    entry = build_entry(version or "Unreleased", date, commits, OVERRIDES)
    if not version:
        entry["unreleased"] = True
    return entry, commits


def all_entries():
    since = "v" + (flag("--since") or FIRST_TAG).lstrip("v")
    tags = all_tags()
    release = (flag("--release") or "").lstrip("v") or None
    entries = []
    for tag in tags:
        if compare_versions(tag, since) < 0:
            continue
        entries.append(entry_for(tag[1:], previous_tag(tags, tag), tag, tag_date(tag))[0])
    last = tags[-1] if tags else None
    if release:
        head = entry_for(release, previous_tag(tags, release), "HEAD", flag("--date") or today())[0]
    else:
        head = entry_for(None, last, "HEAD", None)[0]
    if release or head.get("highlights") or head["sections"]:
        entries.append(head)
    return list(reversed(entries))


def main():
    if has("--audit"):
        frm = flag("--from") or previous_tag(all_tags(), None)
        rows = unreviewed(commits_between(frm, flag("--to") or "HEAD"), OVERRIDES)
        if not rows:
            print(f"Every user-facing commit since {frm or 'the start'} has reviewed wording.")
            return
        print(f"{len(rows)} commit(s) since {frm or 'the start'} would be worded from their own subject. "
              "Add them to scripts/release-notes.overrides.json:\n")
        for row in rows:
            print(f"{row['commit']['hash'][:8]}  [{row['note']['section']}]  {row['commit']['subject']}")
        return

    if has("--all"):
        entries = all_entries()
        changelog = render_changelog(entries, repo_url=REPO_URL)
        if has("--write"):
            write(ROOT / "CHANGELOG.md", changelog)
            write(ROOT / "crates" / "conrod-ui" / "data" / "whats-new.json",
                  json.dumps(app_entries(entries), indent=2) + "\n")
            print(f"Wrote CHANGELOG.md ({len(entries)} sections) and "
                  f"crates/conrod-ui/data/whats-new.json ({len(app_entries(entries))} releases).")
        else:
            sys.stdout.write(changelog)
        return

    tags = all_tags()
    version = (flag("--version") or "").lstrip("v") or None
    to = flag("--to") or "HEAD"
    frm = flag("--from")
    if has("--unreleased"):
        version = None
        frm = frm or (tags[-1] if tags else None)
    elif not version and not frm:
        usage("Say which release: --unreleased, --version <v>, --from/--to, or --all.")
    elif not version:
        version = to.lstrip("v")
        if to == "HEAD":
            usage("--from needs --to <tag> (or --version) so the release has a name.")
    if frm is None and version:
        frm = previous_tag(tags, version)

    known = bool(version) and f"v{version}" in tags
    if flag("--date"):
        date = flag("--date")
    elif version:
        date = tag_date(f"v{version}") if known else today()
    else:
        date = None
    if known and not flag("--to"):
        to = f"v{version}"
    entry, _ = entry_for(version, frm, to, date)

    body = flag("--body")
    js = flag("--json")
    if body:
        write(body, render_release_body(entry))
    if js:
        write(js, json.dumps(entry, indent=2) + "\n")
    if not body and not js:
        print(f"<!-- {entry['version']} ({frm or 'the start'}..{to}) -->\n{render_release_body(entry)}")
    else:
        print(f"Notes for {entry['version']} ({frm or 'the start'}..{to}): "
              f"{sum(len(s['items']) for s in entry['sections'])} item(s).")


if __name__ == "__main__":
    main()
