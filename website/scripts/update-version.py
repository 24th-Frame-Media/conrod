#!/usr/bin/env python3
"""Inject the latest Conrod release version/date into the site.

Fetches https://api.github.com/repos/24th-Frame-Media/conrod/releases/latest
(set GITHUB_TOKEN in CI to avoid rate limits), then rewrites every
[data-version], [data-release-date] and [data-release-url] in the HTML.

Usage:
  python3 scripts/update-version.py                 # update index.html in place
  python3 scripts/update-version.py --out _site     # copy site to _site, then inject
  python3 scripts/update-version.py --out _site --tag v1.2.3 --date "1 Jan 2027"

On any fetch failure the existing defaults in the HTML are kept and a
warning is printed, so a deploy never breaks over a GitHub API blip.
"""
import argparse
import datetime
import json
import os
import re
import shutil
import sys
import urllib.request

API = "https://api.github.com/repos/24th-Frame-Media/conrod/releases/latest"
RELEASES = "https://github.com/24th-Frame-Media/conrod/releases"
SKIP = {".git", ".github", "scripts", "_site", "__pycache__"}


def fetch_latest():
    req = urllib.request.Request(API, headers={"User-Agent": "conrod-website-ci", "Accept": "application/vnd.github+json"})
    token = os.environ.get("GITHUB_TOKEN")
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    with urllib.request.urlopen(req, timeout=20) as r:
        data = json.load(r)
    tag = data["tag_name"]
    published = data.get("published_at", "")
    date = ""
    if published:
        dt = datetime.datetime.fromisoformat(published.replace("Z", "+00:00"))
        date = dt.strftime("%-d %b %Y") if os.name == "posix" else f"{dt.day} {dt.strftime('%b %Y')}"
    return tag, date


def inject(html, tag, date):
    html, nver = re.subn(r"(<[^>]*data-version[^>]*>)[^<]*(</[^>]+>)", rf"\g<1>{tag}\g<2>", html)
    html, ndate = re.subn(r"(<[^>]*data-release-date[^>]*>)[^<]*(</[^>]+>)", rf"\g<1>{date}\g<2>", html)
    html, nurl = re.subn(r'(data-release-url[^>]*href=")[^"]*(")', rf"\g<1>{RELEASES}/tag/{tag}\g<2>", html)
    return html, nver, ndate, nurl


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", help="copy the site into this directory, then inject there")
    ap.add_argument("--tag", help="override the release tag (testing)")
    ap.add_argument("--date", help="override the release date display (testing)")
    args = ap.parse_args()

    if args.tag:
        tag, date = args.tag, args.date or ""
    else:
        try:
            tag, date = fetch_latest()
            if args.date:
                date = args.date
        except Exception as e:  # keep defaults already in the HTML
            print(f"warning: release fetch failed ({e}); keeping defaults in HTML", file=sys.stderr)
            tag = date = ""

    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    if args.out:
        out = os.path.abspath(args.out)
        if os.path.exists(out):
            shutil.rmtree(out)
        shutil.copytree(root, out, ignore=shutil.ignore_patterns(*SKIP, ".gitignore", "README.md"))
        target = os.path.join(out, "index.html")
    else:
        target = os.path.join(root, "index.html")

    if tag:
        html = open(target, encoding="utf-8").read()
        html, nver, ndate, nurl = inject(html, tag, date)
        if not nver:
            print("error: no [data-version] elements found", file=sys.stderr)
            return 1
        open(target, "w", encoding="utf-8").write(html)
        print(f"version {tag} injected ({nver} version, {ndate} date, {nurl} release-url) -> {target}")
    else:
        print(f"no injection, defaults kept -> {target}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
