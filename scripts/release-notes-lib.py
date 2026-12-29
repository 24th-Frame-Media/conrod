"""The pure half of release-notes.py: turns parsed commits into release notes,
with no git and no files. Output shape (one entry per release):
  {version, date?, highlights?, sections: [{title: 'Before you update' | 'New' | 'Improved' | 'Fixed' | 'Known limits', items: [str]}]}

Port of the former release-notes-lib.mjs (and `compareVersions` from the old
frontend whatsNew.mjs); the release tooling is Python-only now, so no build
step needs Node.
"""
import re

_VERSION = re.compile(r"^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z]+(?:\.[0-9A-Za-z]+)*))?$")


def compare_versions(a, b):
    """Oldest first: numbers, then a pre-release before its stable release
    (1.0.0-beta.2 < 1.0.0-beta.10 < 1.0.0)."""
    pa = _VERSION.match(str(a))
    pb = _VERSION.match(str(b))
    if not pa or not pb:
        return -1 if str(a) < str(b) else (1 if str(a) > str(b) else 0)
    for i in (1, 2, 3):
        diff = int(pa[i]) - int(pb[i])
        if diff:
            return diff
    if not pa[4] or not pb[4]:
        return -1 if pa[4] else (1 if pb[4] else 0)
    x = pa[4].split(".")
    y = pb[4].split(".")
    for i in range(max(len(x), len(y))):
        if i >= len(x):
            return -1
        if i >= len(y):
            return 1
        if x[i].isdigit() and y[i].isdigit():
            diff = int(x[i]) - int(y[i])
        else:
            diff = -1 if x[i] < y[i] else (1 if x[i] > y[i] else 0)
        if diff:
            return diff
    return 0


SECTION_TITLES = ["Before you update", "New", "Improved", "Fixed", "Known limits"]

# feat adds something, perf and security make what is there better, fix repairs
# it. Every other type (chore, ci, test, docs, refactor, style, build, merge,
# ...) is dropped. "Before you update" and "Known limits" come only from
# hand-written version notes in overrides.json: no commit type maps to them.
TYPE_SECTION = {"feat": "New", "perf": "Improved", "security": "Improved", "fix": "Fixed"}

# Scopes that only matter to people working on the code, even under feat/fix.
DEV_SCOPES = re.compile(r"^(scripts?|ci|build|deps|test|tests|docs|dev|release|repo|fmt|clippy|lint|plans?|research|bench)$", re.I)
# Wording that gives away a developer-only change.
DEV_ONLY = re.compile(
    r"\b(refactor(ed|ing)?|lint(er|ing)?|clippy|rustfmt|cargo fmt|typecheck|tsc|ci|workflows?|github actions|dependabot|bumps?|bumped|lockfile|changelog|release notes?|harness|fixtures?)\b",
    re.I,
)

SUBJECT = re.compile(r"^(\w+)(?:\(([^)]*)\))?(!)?:\s*(.+)$")
SKIP = "skip"


def parse_subject(subject):
    """`{type, scope, text}` for a conventional-commit subject, or None."""
    m = SUBJECT.match(subject.strip())
    if not m:
        return None
    return {"type": m[1].lower(), "scope": m[2] or "", "text": m[4].strip()}


def sentence(text):
    """'feat(x): add a thing (#12)' -> 'Add a thing.'"""
    line = re.sub(r"(\s*\(#\d+\))+\s*$", "", text)
    line = re.sub(r"\s+", " ", line).strip()
    line = line[:1].upper() + line[1:] if line else line
    return line if re.search(r"[.!?]$", line) else line + "."


def normalise(value, fallback):
    lst = value if isinstance(value, list) else [value]
    out = []
    for item in lst:
        if item is None:
            continue
        if isinstance(item, str):
            if item.strip().lower() == SKIP:
                continue
            out.append({"section": fallback, "text": item.strip()})
        elif isinstance(item, dict) and item.get("text"):
            if item["text"].strip().lower() == SKIP:
                continue
            section = item.get("section")
            out.append({
                "section": section if section in SECTION_TITLES else fallback,
                "text": item["text"].strip(),
            })
    return out


def override_for(commits, commit_hash, fallback):
    """The override for a commit, found by a hash prefix of at least 7
    characters, as a list of `{section, text}` (empty for 'skip')."""
    if not commits:
        return None
    key = next((k for k in commits if len(k) >= 7 and commit_hash.startswith(k)), None)
    if key is None:
        return None
    return normalise(commits[key], fallback)


def classify(commit, overrides=None):
    """What one commit contributes: `{section, text, reviewed}` items.
    `reviewed` is False when the wording comes from the commit subject itself.
    Precedence: overrides file, `Release-note:` trailer, the subject."""
    overrides = overrides or {}
    parsed = parse_subject(commit["subject"])
    section = TYPE_SECTION.get(parsed["type"]) if parsed else None
    fallback = section or "Improved"

    override = override_for(overrides.get("commits"), commit["hash"], fallback)
    if override is not None:
        return [{**n, "reviewed": True} for n in override]

    if not parsed or not section:
        return []
    m = re.search(r"^Release-note:\s*(.+)$", commit.get("body") or "", re.I | re.M)
    if m:
        trailer = m[1].strip()
        return [] if trailer.lower() == SKIP else [{"section": section, "text": trailer, "reviewed": True}]
    if DEV_SCOPES.match(parsed["scope"]) or DEV_ONLY.search(parsed["text"]):
        return []
    return [{"section": section, "text": parsed["text"], "reviewed": False}]


def unreviewed(commits, overrides=None):
    """Commits that carry no override and would be worded from their subject."""
    out = []
    for commit in commits:
        for note in classify(commit, overrides):
            if not note["reviewed"]:
                out.append({"commit": commit, "note": note})
    return out


def build_entry(version, date, commits, overrides=None):
    """One release's notes from its commits (oldest first), plus overrides."""
    overrides = overrides or {}
    extra = (overrides.get("versions") or {}).get(version) or {}
    by_section = {title: [] for title in SECTION_TITLES}
    seen = set()

    def add(note):
        line = sentence(note["text"])
        key = line.lower()
        if key in seen:
            return
        seen.add(key)
        by_section[note["section"]].append(line)

    # A release told by hand says only what 'add' holds.
    for commit in [] if extra.get("handwritten") else commits:
        for note in classify(commit, overrides):
            add(note)
    for note in normalise(extra.get("add"), "Improved") if extra.get("add") is not None else []:
        add(note)

    entry = {"version": version}
    day = extra.get("date") or date
    if day:
        entry["date"] = day
    if extra.get("highlights"):
        entry["highlights"] = extra["highlights"].strip()
    if isinstance(extra.get("points"), list) and extra["points"]:
        entry["points"] = [str(line).strip() for line in extra["points"] if str(line).strip()]
    entry["sections"] = [
        {"title": title, "items": by_section[title]} for title in SECTION_TITLES if by_section[title]
    ]
    return entry


def is_empty(entry):
    return not entry.get("highlights") and not entry["sections"]


def render_body(entry, level=3):
    parts = []
    if entry.get("highlights"):
        parts.append(entry["highlights"])
    for section in entry["sections"]:
        items = "\n".join(f"- {item}" for item in section["items"])
        parts.append(f"{'#' * level} {section['title']}\n\n{items}")
    return "\n\n".join(parts)


def render_release_body(entry):
    return "Maintenance release: no changes you will notice." if is_empty(entry) else render_body(entry, 3)


def render_changelog(entries, repo_url=None):
    head = [
        "# Changelog",
        "",
        "What changed in Conrod, release by release, in plain language. Generated from the git history by",
        "`python3 scripts/release-notes.py --all --write`; wording is steered by `scripts/release-notes.overrides.json`.",
    ]
    if repo_url:
        head += ["", f"Installers and checksums are on the [releases page]({repo_url}/releases)."]
    blocks = []
    for entry in entries:
        title = "Unreleased" if entry.get("unreleased") else entry["version"]
        heading = f"## {title}" + (f" - {entry['date']}" if entry.get("date") else "")
        body = "_No changes you will notice._" if is_empty(entry) else render_body(entry, 3)
        blocks.append(f"{heading}\n\n{body}")
    return "\n\n".join(["\n".join(head), *blocks]) + "\n"


def release_tags(tags):
    """Release tags in version order, oldest first."""
    from functools import cmp_to_key

    keep = [t for t in tags if re.match(r"^v\d+\.\d+\.\d+(-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*)?$", t)]
    return sorted(keep, key=cmp_to_key(compare_versions))


def previous_tag(tags, version):
    """The newest tag older than `version` (or than everything, with none)."""
    ordered = [t for t in release_tags(tags) if not version or compare_versions(t, version) < 0]
    return ordered[-1] if ordered else None


def app_entries(entries):
    """The app's data file: released entries with something to say, newest first."""
    return [e for e in entries if not e.get("unreleased") and not is_empty(e)]
