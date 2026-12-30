#!/usr/bin/env python3
"""Tests for release-notes-lib.py sections, run with: python3 scripts/test-release-notes.py"""
import importlib.util
import unittest
from pathlib import Path

_spec = importlib.util.spec_from_file_location(
    "release_notes_lib", Path(__file__).resolve().parent / "release-notes-lib.py"
)
_lib = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_lib)


def entry_with(notes):
    overrides = {"versions": {"9.9.9": {"handwritten": True, "highlights": "Hi.", "add": notes}}}
    return _lib.build_entry("9.9.9", "2026-01-01", [], overrides)


class Sections(unittest.TestCase):
    def test_before_you_update_first_and_known_limits_last(self):
        entry = entry_with([
            {"section": "Known limits", "text": "A full race day has not been tested yet."},
            {"section": "Fixed", "text": "A crash is fixed."},
            {"section": "Before you update", "text": "Install this one by hand."},
            {"section": "New", "text": "A new thing."},
        ])
        self.assertEqual(
            [s["title"] for s in entry["sections"]],
            ["Before you update", "New", "Fixed", "Known limits"],
        )
        body = _lib.render_release_body(entry)
        self.assertLess(body.index("Before you update"), body.index("### New"))
        self.assertLess(body.index("### Fixed"), body.index("### Known limits"))
        changelog = _lib.render_changelog([entry])
        self.assertIn("### Before you update\n\n- Install this one by hand.", changelog)
        self.assertIn("### Known limits\n\n- A full race day has not been tested yet.", changelog)

    def test_unknown_section_falls_back_to_improved(self):
        entry = entry_with([{"section": "Surprise", "text": "Undated note."}])
        self.assertEqual([s["title"] for s in entry["sections"]], ["Improved"])

    def test_plain_sections_still_render(self):
        entry = entry_with([
            {"section": "New", "text": "A new thing."},
            {"section": "Fixed", "text": "A crash is fixed."},
        ])
        self.assertEqual([s["title"] for s in entry["sections"]], ["New", "Fixed"])


if __name__ == "__main__":
    unittest.main()
