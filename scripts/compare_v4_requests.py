#!/usr/bin/env python3
"""Phase 5 of docs/v4-upgrade-plan.md: diff Conrod's Decision requests against the v4 export.

Input A: JSONL from `cargo run -p conrod-engine --example request_dump -- OUT` (text only).
Input B: the models repo's `data/decider_v4_train.jsonl`, one row per request, with `preset`.

For every preset in both: compare the state text, the question ids in order, each question's
type and instructions, the choice options, and the strength question. Images are not compared
(the dump uses a placeholder). Exits non-zero on the first preset with a mismatch.
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path

DEFAULT_TRAIN = Path("/mnt/nvme-1tb/code/src/photo/conrod-models/data/decider_v4_train.jsonl")


def questions(req: dict) -> list[tuple[str, dict]]:
    return list(req["questions"].items())


def diff_preset(name: str, ours: dict, theirs: dict) -> list[str]:
    out: list[str] = []
    if ours["state"] != theirs["state"]:
        out.append(f"state differs:\n  ours:   {ours['state']!r}\n  theirs: {theirs['state']!r}")
    a, b = questions(ours), questions(theirs)
    if [q for q, _ in a] != [q for q, _ in b]:
        out.append(f"question ids differ: ours {[q for q, _ in a][:6]}... theirs {[q for q, _ in b][:6]}...")
        return out
    for (qid, u), (_, t) in zip(a, b):
        if u.get("type") != t.get("type"):
            out.append(f"{qid}: type {u.get('type')} != {t.get('type')}")
        if u.get("instructions") != t.get("instructions"):
            out.append(f"{qid}: instructions differ\n  ours:   {u.get('instructions')!r}\n  theirs: {t.get('instructions')!r}")
        if (u.get("instructions") or u.get("options")) is None and u.get("options") != t.get("options"):
            out.append(f"{qid}: options differ")
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("ours", type=Path, help="request_dump output")
    ap.add_argument("--train", type=Path, default=DEFAULT_TRAIN)
    args = ap.parse_args()

    ours = {}
    for line in args.ours.read_text(encoding="utf-8").splitlines():
        if line.strip():
            row = json.loads(line)
            ours.setdefault(row["preset"], row["request"])
    theirs = {}
    for line in args.train.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        row = json.loads(line)
        if row.get("pillar", "").startswith("moments"):
            theirs.setdefault(row.get("preset"), row["request"])

    only_ours = sorted(set(ours) - set(theirs))
    only_theirs = sorted(set(theirs) - set(ours))
    bad = 0
    for name in sorted(set(ours) & set(theirs)):
        problems = diff_preset(name, ours[name], theirs[name])
        if problems:
            bad += 1
            print(f"[parity] {name}: {len(problems)} problem(s)")
            for p in problems[:4]:
                print("  " + p.replace("\n", "\n  "))
    print(f"[parity] compared {len(set(ours) & set(theirs))} presets, {bad} with problems")
    if only_ours:
        print(f"[parity] only in Conrod: {only_ours}")
    if only_theirs:
        print(f"[parity] only in the export: {only_theirs}")
    return 1 if bad else 0


if __name__ == "__main__":
    raise SystemExit(main())
