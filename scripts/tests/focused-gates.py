#!/usr/bin/env python3
"""Unit tests for scripts/focused-gates.py path-to-gate mapping."""

import importlib.util
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("focused_gates", ROOT / "scripts/focused-gates.py")
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


class FocusedGatesTests(unittest.TestCase):
    def test_maps_boundary_gates_and_sibling_hints(self):
        gates, hints = MOD.compute_gates([
            "src/application/workflow/sample/types.rs",
            "src/adapters/integrations/slack.rs",
            "src/adapters/persistence/channel_reply.rs",
            "src/adapters/http/pages/rooms.rs",
            "src/adapters/http/routes/rooms.rs",
            "plan/x/phases/p01/docs/logs/R1.evidence.json",
        ], rust_file_structure_changed=True)
        names = [name for name, _ in gates]
        self.assertIn("Transport abstraction boundary", names)
        self.assertIn("Integration boundary", names)
        self.assertIn("Integration documentation", names)
        self.assertIn("Workflow sample boundary", names)
        self.assertIn("Retained workflow evidence", names)
        joined = "\n".join(hints)
        self.assertIn("room_", joined)
        self.assertIn("no_page_reaches_for_a_class_daisyui_5_removed", joined)
        self.assertIn("every_workspace_write", joined)
        self.assertIn("source_modules", joined)

    def test_unrelated_doc_triggers_no_gates(self):
        gates, hints = MOD.compute_gates([
            "README.md",
            "src/application/AGENTS.md",
            "src/adapters/persistence/AGENTS.md",
            "src/adapters/http/pages/AGENTS.md",
        ], rust_file_structure_changed=False)
        self.assertEqual(gates, [])
        self.assertEqual(hints, [])


if __name__ == "__main__":
    unittest.main()
