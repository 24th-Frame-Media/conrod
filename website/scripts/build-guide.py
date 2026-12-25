#!/usr/bin/env python3
"""Build the guide and reference pages into a built copy of the site.

Run it after scripts/update-version.py --out <dir>: this script writes
only <dir>/guide/. Links between Markdown pages become clean relative
addresses, links to other files in the repo go to GitHub, pictures in use
are copied with their size set, and a broken internal link or anchor
fails the build.

Usage:
  python3 scripts/build-guide.py --out _site
  python3 scripts/build-guide.py --out _site --allow-missing

--allow-missing skips pages listed in guide-nav.json whose Markdown does
not exist yet (local work before docs/guide is written). Without it a
missing listed page fails the build.

Only the standard library and the pinned `markdown` package are used.
"""
import argparse
import html as html_mod
import json
import posixpath
import re
import shutil
import sys
from pathlib import Path
from urllib.parse import unquote

try:
    import markdown
except ImportError:
    print("error: the `markdown` package is not installed. Install the pinned "
          "version (markdown==3.11.5); see website/README.md.", file=sys.stderr)
    raise SystemExit(2)

REPO_URL = "https://github.com/24th-Frame-Media/conrod"
BLOB_URL = REPO_URL + "/blob/main/"
SITE_URL = "https://24th-frame-media.github.io/conrod/"

NOTE_MARKERS = {
    "Little tested.": "note-little",
    "Being built.": "note-building",
    "Not in Conrod yet.": "note-notyet",
}
MD_EXTENSIONS = ["attr_list", "fenced_code", "md_in_html", "sane_lists", "tables", "toc"]
IMAGE_EXTS = {".webp", ".png", ".jpg", ".jpeg", ".gif", ".svg", ".avif"}


# -- small helpers ----------------------------------------------------------

def rel_url(current_dir, target):
    """Relative URL from a page directory to a site path. Both end in / or name a file."""
    start = current_dir.strip("/") or "."
    dest = target.strip("/")
    rel = posixpath.relpath(dest or ".", start)
    if target.endswith("/") and not rel.endswith("/"):
        rel += "/"
    return rel


def strip_tags(fragment):
    text = re.sub(r"<[^>]+>", " ", fragment)
    return re.sub(r"\s+", " ", html_mod.unescape(text)).strip()


def github_slug_base(text):
    slug = re.sub(r"[^\w\s-]", "", text.lower(), flags=re.UNICODE)
    return re.sub(r"\s", "-", slug.strip())


def github_slugs(texts):
    """GitHub-style heading slugs, with -1, -2 on repeats."""
    seen, out = {}, []
    for text in texts:
        base = github_slug_base(text)
        n = seen.get(base, 0)
        seen[base] = n + 1
        out.append(base if n == 0 else f"{base}-{n}")
    return out


def markdown_heading_texts(text):
    """Heading texts from Markdown source, ignoring fenced code."""
    texts, in_fence = [], False
    lines = text.splitlines()
    for i, line in enumerate(lines):
        if line.lstrip().startswith(("```", "~~~")):
            in_fence = not in_fence
            continue
        if in_fence:
            continue
        m = re.match(r"#{1,6}\s+(.*?)\s*#*\s*$", line)
        if m:
            texts.append(strip_tags(re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", m.group(1))))
            continue
        if i + 1 < len(lines) and re.fullmatch(r"\s*(=+|-+)\s*", lines[i + 1]) and line.strip():
            texts.append(line.strip())
    return texts


def drop_top_nav_line(text):
    """Remove a wiki page's opening 'Home · Previous · Next' line."""
    lines = text.splitlines()
    seen_h1 = False
    for i, line in enumerate(lines[:8]):
        if re.match(r"#\s", line):
            seen_h1 = True
            continue
        if seen_h1 and re.fullmatch(
            r"\s*\[Home\]\(Home(?:\.md)?\)(?:\s*·\s*(?:Previous|Next):\s*\[[^\]]+\]\([^)]+\))*\s*",
            line,
        ):
            del lines[i]
            break
    return "\n".join(lines) + ("\n" if text.endswith("\n") else "")



def image_size(path):
    """(width, height) of a WebP, PNG, GIF or JPEG file, from its header."""
    data = Path(path).read_bytes()[:262144]
    if len(data) < 32:
        return None
    if data[:3] == b"\x89PN" and data[12:16] == b"IHDR":
        return int.from_bytes(data[16:20], "big"), int.from_bytes(data[20:24], "big")
    if data[:6] in (b"GIF87a", b"GIF89a"):
        return int.from_bytes(data[6:8], "little"), int.from_bytes(data[8:10], "little")
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        fourcc = data[12:16]
        if fourcc == b"VP8X" and len(data) >= 30:
            return (int.from_bytes(data[22:25], "little") + 1,
                    int.from_bytes(data[25:28], "little") + 1)
        if fourcc == b"VP8L" and len(data) >= 25 and data[20] == 0x2F:
            packed = int.from_bytes(data[21:25], "little")
            return (packed & 0x3FFF) + 1, ((packed >> 14) & 0x3FFF) + 1
        if fourcc == b"VP8 " and len(data) >= 30 and data[23:26] == b"\x9D\x01\x2A":
            w = int.from_bytes(data[26:28], "little") & 0x3FFF
            h = int.from_bytes(data[28:30], "little") & 0x3FFF
            return w, h
        return None
    if data[:2] == b"\xFF\xD8":
        i = 2
        sof = {0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF}
        while i + 9 < len(data):
            if data[i] != 0xFF:
                return None
            marker = data[i + 1]
            if marker in sof:
                return (int.from_bytes(data[i + 7:i + 9], "big"),
                        int.from_bytes(data[i + 5:i + 7], "big"))
            if marker in (0xD8, 0x01) or 0xD0 <= marker <= 0xD9:
                i += 2
                continue
            i += 2 + int.from_bytes(data[i + 2:i + 4], "big")
        return None
    return None


# -- page model -------------------------------------------------------------

class Page:
    def __init__(self, group, entry):
        self.group = group
        self.title = entry["title"]
        self.slug = entry["slug"]
        prefix = group.get("prefix", "")
        self.url_dir = "guide/" + (prefix + "/" if prefix else "") + self.slug + "/"
        self.source = entry["source"]  # repo-relative logical path
        self.actual = None              # filesystem path to read
        self.present = False
        self.html = ""
        self.anchor_map = {}            # author (GitHub) anchor -> rendered id
        self.actual_ids = set()
        self.headings = []              # (level, id, text)
        self.h2s = []
        self.summary = entry.get("summary", "")
        self.prev = None
        self.next = None


def render_page(page, text):
    body = markdown.markdown(text, extensions=MD_EXTENSIONS, output_format="html5")
    found = []
    for m in re.finditer(r'<h([1-6])\s+id="([^"]+)"[^>]*>(.*?)</h\1>', body, re.S):
        found.append((int(m.group(1)), m.group(2), strip_tags(m.group(3))))
    page.headings = found
    page.actual_ids = {hid for _, hid, _ in found}
    gh = github_slugs([t for _, _, t in found])
    page.anchor_map = {g: hid for g, (_, hid, _) in zip(gh, found)}
    # One h1 per page: drop in the menu title if missing, demote extras to h2.
    h1_count = sum(1 for level, _, _ in found if level == 1)
    if h1_count == 0:
        body = f"<h1>{html_mod.escape(page.title)}</h1>\n" + body
        page.h2s = [(hid, t) for level, hid, t in found if level == 2]
    elif h1_count == 1:
        page.h2s = [(hid, t) for level, hid, t in found if level == 2]
    else:
        page.h2s = []
        seen_h1 = False
        for level, hid, t in found:
            if level == 1:
                if seen_h1:
                    page.h2s.append((hid, t))
                seen_h1 = True
            elif level == 2:
                page.h2s.append((hid, t))
        state = {"open_seen": False, "close_seen": False}
        def demote(m):
            if m.group(1):  # closing tag
                if state["close_seen"]:
                    return "</h2>"
                state["close_seen"] = True
                return m.group(0)
            if state["open_seen"]:
                return "<h2" + m.group(2) + ">"
            state["open_seen"] = True
            state["close_seen"] = False
            return m.group(0)
        body = re.sub(r'<(/?)h1(\s[^>]*)?>', demote, body)
    page.html = body


def transform_notes(body):
    markers = "|".join(re.escape(m) for m in NOTE_MARKERS)
    pattern = re.compile(r"<blockquote>(.*?)</blockquote>", re.S)
    lead = re.compile(r"^\s*<p>(?:<strong>\s*)?(" + markers + r")(?:\s*</strong\s*>)?")
    para_re = re.compile(r"<p\b[^>]*>.*?</p>", re.S)

    def repl(m):
        inner = m.group(1)
        paras = para_re.findall(inner)
        if not paras or "<p" not in inner:
            lm = lead.match(inner)
            if lm:
                return f'<blockquote class="note {NOTE_MARKERS[lm.group(1)]}">{inner}</blockquote>'
            return m.group(0)
        # Consecutive notes merge into one blockquote in Markdown, one
        # paragraph each. Split back into one note per marker paragraph.
        groups = []  # (class or None, [paragraphs])
        for para in paras:
            lm = lead.match(para)
            if lm:
                groups.append((NOTE_MARKERS[lm.group(1)], [para]))
            elif groups:
                groups[-1][1].append(para)
            else:
                groups.append((None, [para]))
        if all(cls is None for cls, _ in groups):
            return m.group(0)
        out = []
        for cls, members in groups:
            joined = "".join(members)
            if cls is None:
                out.append(f"<blockquote>{joined}</blockquote>")
            else:
                out.append(f'<blockquote class="note {cls}">{joined}</blockquote>')
        # Anything that is not a plain paragraph stays as it was.
        if para_re.sub("", inner).strip():
            return m.group(0)
        return "".join(out)
    return pattern.sub(repl, body)


KEY_ATOM = r"(?:[A-Za-z0-9]|[?+\-\\]|Enter|Escape|Esc|Space|Tab|F(?:[1-9]|1[0-2]))"
KEY_COMBO = r"(?:(?:Ctrl|Alt|Shift|Meta|Command|Cmd)(?:\+[A-Za-z0-9]+)+)"
KEY_SLASH = KEY_ATOM + r"(?:\s*/\s*" + KEY_ATOM + r")+"


def _kbd_part(part):
    return f"<kbd>{html_mod.escape(part)}</kbd>"


def _keyify_atom(atom):
    if "+" in atom:
        return "".join(_kbd_part(p) for p in atom.split("+"))
    return _kbd_part(atom)


def transform_keys(body):
    """Bold key names become <kbd>; so does the shortcut table's first column."""
    def strong_repl(m):
        text = m.group(1)
        if "/" in text:
            return " / ".join(_keyify_atom(p.strip()) for p in text.split("/"))
        return _keyify_atom(text)
    body = re.sub(r"<strong>(" + KEY_COMBO + "|" + KEY_SLASH + "|" + KEY_ATOM + r")</strong>",
                  strong_repl, body)

    def keyify_cell_text(text):
        parts = []
        for chunk in text.split(", "):
            atoms = []
            for atom in chunk.split(" / "):
                if " to " in atom and all(len(p.strip()) <= 12 and " " not in p.strip() for p in atom.split(" to ")):
                    atoms.append(" to ".join(_keyify_atom(p.strip()) for p in atom.split(" to ")))
                elif "+" in atom:
                    atoms.append(_keyify_atom(atom))
                elif " " not in atom:
                    atoms.append(_kbd_part(atom))
                else:
                    atoms.append(html_mod.escape(atom))
            parts.append(" / ".join(atoms))
        return ", ".join(parts)

    def table_repl(m):
        table = m.group(0)
        head = re.search(r"<thead>.*?<tr[^>]*>(.*?)</tr>", table, re.S)
        if not head:
            return table
        cells = re.findall(r"<t[hd]\b[^>]*>(.*?)</t[hd]>", head.group(1), re.S)
        if not cells or strip_tags(cells[0]) != "Key":
            return table
        tbody_m = re.search(r"(<tbody>)(.*?)(</tbody>)", table, re.S)
        if not tbody_m:
            return table
        def row_repl(rm):
            inner = rm.group(1)
            done = [False]
            def cell_repl(cm):
                if done[0]:
                    return cm.group(0)
                done[0] = True
                text = html_mod.unescape(strip_tags(cm.group(3)))
                return f"<td{cm.group(2)}>{keyify_cell_text(text)}</td>"
            inner = re.sub(r"<(td)\b([^>]*)>(.*?)</td>", lambda cm: cell_repl(cm) if not done[0] else cm.group(0), inner, flags=re.S)
            return f"<tr>{inner}</tr>"
        new_tbody = re.sub(r"<tr[^>]*>(.*?)</tr>", row_repl, tbody_m.group(2), flags=re.S)
        return table[:tbody_m.start()] + tbody_m.group(1) + new_tbody + tbody_m.group(3) + table[tbody_m.end():]
    body = re.sub(r"<table\b[^>]*>.*?</table>", table_repl, body, flags=re.S)
    return body


def wrap_tables(body):
    def repl(m):
        table = m.group(0)
        headers = []
        head_m = re.search(r"<thead>(.*?)</thead>", table, re.S)
        if head_m:
            first_tr = re.search(r"<tr[^>]*>(.*?)</tr>", head_m.group(1), re.S)
            if first_tr:
                headers = [strip_tags(c) for c in
                           re.findall(r"<t[hd]\b[^>]*>(.*?)</t[hd]>", first_tr.group(1), re.S)]
        if len(headers) >= 3:
            table = re.sub(r"<table\b([^>]*)>", r'<table role="table" class="gtab-stack"\1>', table, count=1)
            table = re.sub(r"<thead\b([^>]*)>", r'<thead role="rowgroup"\1>', table, count=1)
            table = re.sub(r"<tbody\b([^>]*)>", r'<tbody role="rowgroup"\1>', table, count=1)
            table = re.sub(r"<tr\b[^>]*>", '<tr role="row">', table)
            table = re.sub(r"(<th)\b([^>]*)>", r'\1 role="columnheader"\2>', table)
            # thead rows already got role="row" above; label only body cells, row by row
            tbody_m = re.search(r"(<tbody[^>]*>)(.*?)(</tbody>)", table, re.S)
            if tbody_m:
                inner = tbody_m.group(2)
                def row_repl2(rm):
                    done = [0]
                    def cell_repl2(cm):
                        i = done[0]
                        done[0] += 1
                        label = headers[i] if i < len(headers) else ""
                        lab = f' data-label="{html_mod.escape(label, quote=True)}"' if label else ""
                        return f'<td role="cell"{lab}{cm.group(1)}>{cm.group(2)}</td>'
                    cells = re.sub(r"<td\b([^>]*)>(.*?)</td>", cell_repl2, rm.group(1), flags=re.S)
                    return f'<tr role="row">{cells}</tr>'
                inner = re.sub(r"<tr[^>]*>(.*?)</tr>", row_repl2, inner, flags=re.S)
                table = table[:tbody_m.start()] + tbody_m.group(1) + inner + tbody_m.group(3) + table[tbody_m.end():]
        return ('<div class="tscroll gtable" tabindex="0" role="region" '
                f'aria-label="Scrollable table">{table}</div>')
    return re.sub(r"<table\b[^>]*>.*?</table>", repl, body, flags=re.S)


# -- link and picture rewriting ----------------------------------------------

class Rewriter:
    def __init__(self, repo_root, guide_dir_override, pages_by_key, missing_keys, allow_missing):
        self.repo_root = Path(repo_root)
        self.guide_dir = Path(guide_dir_override) if guide_dir_override else None
        self.pages_by_key = pages_by_key      # logical path minus .md, lower -> Page
        self.missing_keys = missing_keys
        self.allow_missing = allow_missing
        self.errors = []
        self.warnings = []
        self.assets = {}                      # logical path -> filesystem path
        self._ext_slug_cache = {}

    def error(self, page, href, detail):
        self.errors.append(f"{page.source}: broken link {href!r} ({detail})")

    def repo_file(self, logical):
        p = self.repo_root / logical
        return p if p.is_file() else None

    def actual_relative(self, page, decoded):
        """File next to the page source as read (guide stand-ins), if any."""
        base = Path(page.actual).parent if page.actual else self.repo_root / posixpath.dirname(page.source)
        cand = Path(posixpath.normpath(base / decoded))
        return cand if cand.is_file() else None

    def external_md_anchors(self, logical):
        if logical not in self._ext_slug_cache:
            f = self.repo_file(logical)
            slugs = set()
            if f:
                slugs = set(github_slugs(markdown_heading_texts(
                    drop_top_nav_line(f.read_text(encoding="utf-8")))))
            self._ext_slug_cache[logical] = slugs
        return self._ext_slug_cache[logical]

    def anchor_for(self, page, href, frag, target_page=None):
        dest = target_page or page
        if not frag:
            return ""
        if frag in dest.anchor_map:
            return "#" + dest.anchor_map[frag]
        if frag in dest.actual_ids:
            return "#" + frag
        self.error(page, href, f"no heading with anchor #{frag} on {dest.source}")
        return "#" + frag

    def rewrite_href(self, page, href):
        if not href or href.startswith(("mailto:", "tel:", "data:", "javascript:")):
            return href
        if href.startswith(("http://", "https://", "//")):
            blob = re.match(re.escape(BLOB_URL) + r"([^#?]+)(.*)", href)
            if blob:
                logical = unquote(blob.group(1))
                key = logical[:-3].lower() if logical.lower().endswith(".md") else logical.lower()
                target = self.pages_by_key.get(key)
                frag = blob.group(2).split("#", 1)[1] if "#" in blob.group(2) else ""
                if target is not None:
                    return rel_url(page.url_dir, target.url_dir) + self.anchor_for(page, href, frag, target)
                if key == "docs/wiki/home":
                    return rel_url(page.url_dir, "guide/")
                if self.repo_file(logical) is None and not logical.endswith("/"):
                    self.error(page, href, f"no such file {logical} in the repo")
            return href
        if href.startswith("/"):
            return href
        path_part, _, frag = href.partition("#")
        path_part, _, query = path_part.partition("?")
        decoded = unquote(path_part)
        suffix = ("?" + query if query else "")
        if decoded == "":
            return self.anchor_for(page, href, frag) if frag else href
        logical_dir = posixpath.dirname(page.source)
        resolved = posixpath.normpath(posixpath.join(logical_dir, decoded))
        if resolved == ".." or resolved.startswith("../"):
            self.error(page, href, "link leaves the repo")
            return href
        key = resolved[:-3].lower() if resolved.lower().endswith(".md") else resolved.lower()
        if key == "docs/wiki/home":
            return rel_url(page.url_dir, "guide/") + suffix + self.anchor_for(page, href, frag, _GUIDE_HOME)
        target = self.pages_by_key.get(key)
        if target is not None:
            return rel_url(page.url_dir, target.url_dir) + suffix + self.anchor_for(page, href, frag, target)
        if key in self.missing_keys:
            if self.allow_missing:
                self.warnings.append(f"{page.source}: link {href!r} points at a page that is not built yet")
            else:
                self.error(page, href, f"target page {resolved} is not built")
            return BLOB_URL + resolved + ("#" + frag if frag else "")
        fs = self.repo_file(resolved) or self.actual_relative(page, decoded)
        if fs is None:
            self.error(page, href, f"no such file {resolved}")
            return href
        if resolved.lower().endswith(".md") and frag and frag not in self.external_md_anchors(resolved):
            self.error(page, href, f"no heading with anchor #{frag} in {resolved}")
        return BLOB_URL + resolved + suffix + ("#" + frag if frag else "")

    def rewrite_img_tag(self, page, tag):
        attrs = re.findall(r'([\w-]+)\s*=\s*"([^"]*)"', tag)
        values = {}
        order = []
        for name, value in attrs:
            if name not in values:
                order.append(name)
            values[name] = html_mod.unescape(value)
        src = values.get("src", "")
        if not src or src.startswith(("http://", "https://", "//", "data:", "/")):
            return tag
        decoded = unquote(src.partition("#")[0].partition("?")[0])
        logical_dir = posixpath.dirname(page.source)
        resolved = posixpath.normpath(posixpath.join(logical_dir, decoded)) if decoded else ""
        if resolved.startswith("../"):
            self.error(page, src, "picture path leaves the repo")
            return tag
        fs = self.repo_file(resolved) or self.actual_relative(page, decoded)
        if fs is None:
            self.error(page, src, f"no such picture {resolved}")
            return tag
        if resolved.startswith("website/"):
            # A picture the site already ships: reuse that copy, do not duplicate it.
            values["src"] = rel_url(page.url_dir, resolved[len("website/"):])
        else:
            self.assets[resolved] = fs
            values["src"] = rel_url(page.url_dir, "guide/assets/" + resolved)
        if "alt" not in values:
            values["alt"] = ""
            order.append("alt")
            self.warnings.append(f"{page.source}: picture {src!r} has no alt text")
        elif values["alt"] == "":
            self.warnings.append(f"{page.source}: picture {src!r} has empty alt text")
        if "width" not in values or "height" not in values:
            size = image_size(fs)
            if size is None:
                self.error(page, src, f"cannot read the size of {resolved}; width and height are required")
            else:
                for name, val in (("width", size[0]), ("height", size[1])):
                    if name not in values:
                        values[name] = str(val)
                        order.append(name)
        if "loading" not in values:
            values["loading"] = "lazy"
            order.append("loading")
        if "decoding" not in values:
            values["decoding"] = "async"
            order.append("decoding")
        rebuilt = " ".join(f'{name}="{html_mod.escape(values[name], quote=True)}"' for name in order)
        return f"<img {rebuilt}>"

class _GuideHome:
    """Stand-in so anchors on the guide start page resolve (it has few ids)."""
    source = "docs/wiki/Home.md"
    anchor_map = {}
    actual_ids = set()


_GUIDE_HOME = _GuideHome()


# -- page template ------------------------------------------------------------

GITHUB_ICON = ('<svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24">'
               '<path fill="currentColor" d="M12 .5C5.65.5.5 5.65.5 12c0 5.08 3.29 9.39 7.86 10.91.58.11.79-.25.79-.56v-2.17'
               'c-3.2.7-3.87-1.36-3.87-1.36-.52-1.33-1.28-1.68-1.28-1.68-1.05-.72.08-.7.08-.7 1.16.08 1.77 1.19 1.77 1.19 '
               '1.03 1.77 2.7 1.26 3.36.96.1-.75.4-1.26.73-1.55-2.55-.29-5.24-1.28-5.24-5.68 0-1.26.45-2.28 1.19-3.09-.12-.29-.52-1.46.11-3.05 '
               '0 0 .97-.31 3.17 1.18a11 11 0 0 1 5.77 0c2.2-1.49 3.17-1.18 3.17-1.18.63 1.59.23 2.76.11 3.05.74.81 1.19 1.83 1.19 3.09 '
               '0 4.41-2.69 5.38-5.25 5.67.41.36.78 1.06.78 2.14v3.17c0 .31.21.68.8.56A11.51 11.51 0 0 0 23.5 12C23.5 5.65 18.35.5 12 .5z"/></svg>')


def nav_lists(groups_present, current_url_dir, current_page, rel):
    out = []
    for group, pages in groups_present:
        out.append(f'<p class="gnav-group">{html_mod.escape(group["title"])}</p><ul class="gnav-list">')
        for p in pages:
            cur = ' aria-current="page"' if current_page is p else ""
            out.append(f'<li><a href="{rel(p.url_dir)}"{cur}>{html_mod.escape(p.title)}</a></li>')
        out.append("</ul>")
    return "".join(out)


def search_form(url_dir, rel, index):
    idx = html_mod.escape(rel("guide/search-index.json"), quote=True)
    # rel("/") is the site root relative to this page (e.g. ../../)
    base = html_mod.escape(rel("/"), quote=True)
    return (
        f'<form class="gsearch" role="search" method="get" action="{html_mod.escape(rel(url_dir), quote=True)}" '
        f'data-index="{idx}" data-base="{base}">'
        f'<label class="gsearch-label" for="gsearch-q-{index}">Search the guide</label>'
        f'<span class="gsearch-row"><input id="gsearch-q-{index}" name="q" type="search" '
        f'placeholder="Search pages" autocomplete="off">'
        f'<button type="submit" class="btn ghost btn-sm">Search</button></span>'
        f'<noscript><p class="gsearch-status">Search needs JavaScript.</p></noscript>'
        f'</form>'
    )


def render_document(*, url_dir, title, description, body_html, groups_present, current_page,
                    is_start, h2s, prev_page, next_page, source_logical):
    def rel(target):
        return rel_url(url_dir, target)
    cur = current_page
    lists = nav_lists(groups_present, url_dir, cur, rel)
    home_current = ' aria-current="page"' if is_start else ""
    sidebar = (
        '<aside class="gside">'
        f'<p class="ghome-link"><a href="{rel("guide/")}"{home_current}>Guide</a></p>'
        + search_form(url_dir, rel, 1)
        + f'<nav aria-label="Guide and reference">{lists}</nav>'
        + '</aside>'
    )
    mobile_menu = (
        '<details class="gmenu-m"><summary>Menu</summary><div class="gmenu-in">'
        f'<p class="ghome-link"><a href="{rel("guide/")}"{home_current}>Guide</a></p>'
        + f'<nav aria-label="Guide and reference">{lists}</nav>'
        + '</div></details>'
    )
    # On phones the search field sits above the Menu, not inside it.
    top_search = f'<div class="gsearch-top">{search_form(url_dir, rel, 2)}</div>'
    onpage_d = onpage_m = ""
    if len(h2s) >= 3:
        items = "".join(f'<li><a href="#{html_mod.escape(hid, quote=True)}">{html_mod.escape(t)}</a></li>'
                        for hid, t in h2s)
        onpage_d = (f'<aside class="gonpage-d"><nav aria-label="On this page">'
                    f'<p class="gonpage-title">On this page</p><ul>{items}</ul></nav></aside>')
        onpage_m = (f'<details class="gonpage-m"><summary>On this page</summary>'
                    f'<nav aria-label="On this page"><ul>{items}</ul></nav></details>')
    pn = ""
    if prev_page is not None or next_page is not None:
        bits = ['<nav class="gpn" aria-label="More pages">']
        if prev_page is not None:
            bits.append(f'<a class="gpn-link" href="{rel(prev_page.url_dir)}">'
                        f'<span class="gpn-label">Previous</span><span class="gpn-title">{html_mod.escape(prev_page.title)}</span></a>')
        else:
            bits.append('<span></span>')
        if next_page is not None:
            bits.append(f'<a class="gpn-link gpn-next" href="{rel(next_page.url_dir)}">'
                        f'<span class="gpn-label">Next</span><span class="gpn-title">{html_mod.escape(next_page.title)}</span></a>')
        bits.append("</nav>")
        pn = "".join(bits)
    improve = ""
    if source_logical:
        improve = (f'<p class="gimprove"><a href="{BLOB_URL}{html_mod.escape(source_logical, quote=True)}">'
                   f'Improve this page</a></p>')
    wrap_class = "wrap gwrap" + (" gwrap-rail" if onpage_d else "")
    top_guide_current = ' aria-current="page"' if is_start else ""
    doc_title = title if title == "Conrod guide" else f"{title} · Conrod"
    doc = f"""<!doctype html>
<html lang="en-AU">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{html_mod.escape(doc_title)}</title>
<meta name="description" content="{html_mod.escape(description, quote=True)}">
<meta property="og:type" content="website">
<meta property="og:title" content="{html_mod.escape(doc_title)}">
<meta property="og:description" content="{html_mod.escape(description, quote=True)}">
<meta property="og:url" content="{SITE_URL}{url_dir}">
<meta name="theme-color" content="#1e1e1e">
<meta name="color-scheme" content="dark">
<link rel="icon" href="{rel('assets/icons/conrod.svg')}" type="image/svg+xml">
<link rel="preload" href="{rel('assets/fonts/noto-sans-latin-var.woff2')}" as="font" type="font/woff2" crossorigin>
<link rel="preload" href="{rel('assets/fonts/cascadia-mono-latin-var.woff2')}" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="{rel('style.css')}">
<link rel="stylesheet" href="{rel('guide/guide.css')}">
<script src="{rel('guide/guide-search.js')}" defer></script>
</head>
<body class="guide">
<a class="skip" href="#main">Skip to content</a>
<header class="head">
  <div class="wrap head-in">
    <a class="brand" href="{rel('index.html')}"><img src="{rel('assets/icons/conrod-mark.svg')}" alt="" width="28" height="28"><span>Conrod</span></a>
    <nav class="gnav-top" aria-label="Primary">
      <a href="{rel('guide/')}"{top_guide_current}>Guide</a><a href="{rel('index.html')}">Website</a><a class="gh" href="{REPO_URL}" aria-label="Conrod on GitHub">{GITHUB_ICON}</a><a class="btn btn-sm" href="{rel('index.html')}#download">Download</a>
    </nav>
  </div>
</header>
<div class="{wrap_class}">
  {sidebar}
  <div class="gmaincol">
    {top_search}
    {mobile_menu}
    <main id="main" tabindex="-1">
      <section class="gsearch-panel" hidden aria-label="Search results">
        <p class="gsearch-status" aria-live="polite"></p>
        <ul class="gsearch-results"></ul>
      </section>
      {onpage_m}
      <article class="prose">
{body_html}
      </article>
      {improve}
      {pn}
    </main>
  </div>
  {onpage_d}
</div>
<footer>
  <div class="wrap gfoot-in">
    <span>Conrod guide and reference, by <a href="https://www.24thframe.media">24th Frame Media</a></span>
    <span><a href="{rel('index.html')}">Conrod website</a> · <a href="{REPO_URL}">GitHub</a> · No analytics or cookies</span>
  </div>
</footer>
</body>
</html>
"""
    return doc


# -- main build ----------------------------------------------------------------

def main(argv=None):
    ap = argparse.ArgumentParser(description="Build the guide and reference pages into a built site copy.")
    ap.add_argument("--out", required=True, help="built site copy to add guide/ to (run update-version.py first)")
    ap.add_argument("--repo-root", help="repo root (default: two folders above this script)")
    ap.add_argument("--guide-dir", help="read guide pages from this folder instead of docs/guide (local stand-ins)")
    ap.add_argument("--allow-missing", action="store_true",
                    help="skip listed pages whose Markdown does not exist yet")
    args = ap.parse_args(argv)

    script_dir = Path(__file__).resolve().parent
    website_dir = script_dir.parent
    repo_root = Path(args.repo_root).resolve() if args.repo_root else (website_dir.parent).resolve()
    out = Path(args.out).resolve()
    guide_override = Path(args.guide_dir).resolve() if args.guide_dir else None

    nav_path = website_dir / "guide-nav.json"
    try:
        nav = json.loads(nav_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as e:
        print(f"error: cannot read {nav_path}: {e}", file=sys.stderr)
        return 1
    groups = nav.get("groups") or []
    if not groups:
        print(f"error: {nav_path}: no groups listed", file=sys.stderr)
        return 1

    all_pages = []
    missing = []
    for group in groups:
        for entry in group.get("pages") or []:
            if not re.fullmatch(r"[a-z0-9]+(-[a-z0-9]+)*", entry.get("slug", "")):
                print(f"error: {nav_path}: bad slug {entry.get('slug')!r}", file=sys.stderr)
                return 1
            if not str(entry.get("summary", "")).strip():
                print(f"error: {nav_path}: page {entry.get('slug')!r} has no summary; "
                      "every page needs one (used on the start page and as its description)",
                      file=sys.stderr)
                return 1
            page = Page(group, entry)
            if guide_override is not None and posixpath.dirname(page.source) == "docs/guide":
                page.actual = guide_override / Path(page.source).name
            else:
                page.actual = repo_root / page.source
            page.present = page.actual.is_file()
            all_pages.append(page)
            if not page.present:
                missing.append(page)

    if missing and not args.allow_missing:
        for p in missing:
            shown = p.source if guide_override is None or "docs/guide" not in p.source else str(p.actual)
            print(f"error: guide page listed in guide-nav.json is missing: {shown}", file=sys.stderr)
        print("hint: write the page, or build locally with --allow-missing", file=sys.stderr)
        return 1

    present = [p for p in all_pages if p.present]
    for p in missing:
        print(f"warning: skipping missing page {p.source} (--allow-missing)", file=sys.stderr)

    # Per-group previous/next from the nav order.
    for group in groups:
        members = [p for p in present if p.group is group]
        for i, p in enumerate(members):
            p.prev = members[i - 1] if i > 0 else None
            p.next = members[i + 1] if i + 1 < len(members) else None

    pages_by_key = {}
    for p in present:
        key = p.source[:-3].lower() if p.source.lower().endswith(".md") else p.source.lower()
        pages_by_key[key] = p
    missing_keys = {(p.source[:-3].lower() if p.source.lower().endswith(".md") else p.source.lower())
                    for p in missing}

    rewriter = Rewriter(repo_root, guide_override, pages_by_key, missing_keys, args.allow_missing)
    for p in present:
        text = drop_top_nav_line(p.actual.read_text(encoding="utf-8"))
        render_page(p, text)

    for p in present:
        body = wrap_tables(transform_keys(transform_notes(p.html)))
        p.final_html = re.sub(r'(<a\b[^>]*\bhref=")([^"]*)(")',
                              lambda m: m.group(1) + html_mod.escape(
                                  rewriter.rewrite_href(p, html_mod.unescape(m.group(2))), quote=True) + m.group(3),
                              re.sub(r'<img\b[^>]*>', lambda m: rewriter.rewrite_img_tag(p, m.group(0)), body))

    if rewriter.errors:
        for e in rewriter.errors:
            print(f"error: {e}", file=sys.stderr)
        return 1
    for w in rewriter.warnings:
        print(f"warning: {w}", file=sys.stderr)

    groups_present = []
    for group in groups:
        members = [p for p in present if p.group is group]
        if members:
            groups_present.append((group, members))

    # Guide start page, made from the nav and its summaries.
    start_bits = ["<h1>Conrod guide</h1>",
                  "<p class=\"ghome-intro\">Pick the job you're doing, or look something up.</p>"]
    for group, members in groups_present:
        if group.get("prefix"):
            start_bits.append("<h2>Look something up</h2><ul class=\"gref-list\">")
            for p in members:
                start_bits.append(
                    f'<li><a href="{rel_url("guide/", p.url_dir)}">{html_mod.escape(p.title)}</a>'
                    f'<span class="gref-summary">{html_mod.escape(p.summary)}</span></li>')
            start_bits.append("</ul>")
        else:
            start_bits.append(f"<h2>{html_mod.escape(group['title'])}</h2><ul class=\"gjob-grid\">")
            for p in members:
                start_bits.append(
                    f'<li><a class="gjob-card" href="{rel_url("guide/", p.url_dir)}">'
                    f'<span class="gjob-title">{html_mod.escape(p.title)}</span>'
                    f'<span class="gjob-summary">{html_mod.escape(p.summary)}</span></a></li>')
            start_bits.append("</ul>")
    start_html = "\n".join(start_bits)

    # Search index, one entry per H2 section (fetched only when search is used).
    # The start page itself is not a result.
    index_entries = []
    for p in present:
        h1_id = next((hid for level, hid, _ in p.headings if level == 1), "")
        bounds = []
        for m in re.finditer(r'<h2\s+id="([^"]+)"[^>]*>(.*?)</h2>', p.final_html, re.S):
            bounds.append((m.start(), m.end(), m.group(1), strip_tags(m.group(2))))
        sections = [(None, h1_id, p.final_html[:bounds[0][0]] if bounds else p.final_html)]
        for i, (start, end, hid, htext) in enumerate(bounds):
            stop = bounds[i + 1][0] if i + 1 < len(bounds) else len(p.final_html)
            sections.append((htext, hid, p.final_html[end:stop]))
        for heading, anchor, fragment in sections:
            text = strip_tags(fragment)
            if not text:
                continue
            index_entries.append({
                "title": p.title,
                "heading": heading or "",
                "url": p.url_dir + (f"#{anchor}" if anchor else ""),
                "text": text,
            })

    guide_css = website_dir / "guide.css"
    guide_js = website_dir / "guide-search.js"
    for asset in (guide_css, guide_js):
        if not asset.is_file():
            print(f"error: cannot find {asset}", file=sys.stderr)
            return 1

    out_guide = out / "guide"
    if out_guide.exists():
        shutil.rmtree(out_guide)
    out_guide.mkdir(parents=True)

    for logical, fs in sorted(rewriter.assets.items()):
        dest = out_guide / "assets" / logical
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(fs, dest)
    shutil.copyfile(guide_css, out_guide / "guide.css")
    shutil.copyfile(guide_js, out_guide / "guide-search.js")
    (out_guide / "search-index.json").write_text(
        json.dumps(index_entries, ensure_ascii=False), encoding="utf-8")

    for p in present:
        doc = render_document(
            url_dir=p.url_dir, title=p.title,
            description=p.summary,
            body_html=p.final_html, groups_present=groups_present, current_page=p,
            is_start=False, h2s=p.h2s, prev_page=p.prev, next_page=p.next,
            source_logical=p.source)
        dest = out / p.url_dir / "index.html"
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(doc, encoding="utf-8")

    start_doc = render_document(
        url_dir="guide/", title="Conrod guide",
        description="Pick the job you're doing, or look something up.",
        body_html=start_html, groups_present=groups_present, current_page=None,
        is_start=True, h2s=[], prev_page=None, next_page=None, source_logical=None)
    (out_guide / "index.html").write_text(start_doc, encoding="utf-8")

    print(f"guide: built {len(present)} pages plus the start page into {out_guide}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
