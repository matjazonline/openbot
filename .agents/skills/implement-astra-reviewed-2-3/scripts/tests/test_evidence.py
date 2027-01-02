#!/usr/bin/env python3
"""Retention, zero-test, sibling-conflict, and snapshot tests in temporary Git repositories."""

import contextlib
import io
import hashlib
import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location(
    "check_evidence", SCRIPTS_DIR / "check-evidence.py"
)
CHECK = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(CHECK)


class EvidenceTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.repo = Path(self.temp.name).resolve()
        self.run_git("init", "-q")
        self.records = self.repo / "plan/topic/phases/p01/docs"
        self.logs = self.records / "logs"
        self.logs.mkdir(parents=True)
        self.output = self.logs / "R1-tests.txt"
        self.output.write_text("one exercised assertion passed\n")
        self.manifest = self.logs / "R1.evidence.json"
        self.data = {
            "version": 1, "round": "R1", "artifact": "a" * 64,
            "checks": [{
                "criteria": ["AC1"], "command": "cargo test named_test",
                "fixture": "owned-test-database", "status": "PASS",
                "files": [{"path": "logs/R1-tests.txt", "sha256": self.hash(self.output)}],
            }],
        }
        self.save()

    def run_git(self, *args):
        return subprocess.run(
            ["git", "-C", str(self.repo), *args], check=True, capture_output=True
        )

    @staticmethod
    def hash(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    def save(self):
        self.manifest.write_text(json.dumps(self.data))

    def rejected(self, message):
        self.save()
        with self.assertRaisesRegex(CHECK.InvalidEvidence, message):
            CHECK.validate(self.manifest, self.repo)

    def test_local_untracked_and_strict_tracked_evidence(self):
        self.assertEqual(CHECK.validate(self.manifest, self.repo)["PASS"], 1)
        with self.assertRaisesRegex(CHECK.InvalidEvidence, "not tracked"):
            CHECK.validate(self.manifest, self.repo, True)
        self.run_git("add", ".")
        self.assertEqual(CHECK.validate(self.manifest, self.repo, True)["PASS"], 1)

    def test_ignored_output_requires_actual_tracking(self):
        (self.repo / ".gitignore").write_text("*.log\n")
        ignored = self.logs / "R1-tests.log"
        self.output.rename(ignored)
        self.data["checks"][0]["files"][0]["path"] = "logs/R1-tests.log"
        self.rejected("ignored and untracked")
        self.run_git("add", "-f", str(ignored))
        self.assertEqual(CHECK.validate(self.manifest, self.repo)["PASS"], 1)

    def test_manifest_itself_cannot_be_ignored(self):
        (self.repo / ".gitignore").write_text("*.evidence.json\n")
        self.rejected("ignored and untracked")

    def test_missing_and_changed_evidence(self):
        self.output.unlink()
        self.rejected("missing evidence")
        self.output.write_text("different run")
        self.rejected("hash mismatch")

    def test_paths_cannot_escape_records(self):
        for path in ("../outside.txt", str(self.repo / "outside.txt")):
            with self.subTest(path=path):
                self.data["checks"][0]["files"][0]["path"] = path
                self.rejected("relative to phase")

    def test_symlink_escape_and_ignored_internal_target(self):
        outside = self.repo / "outside.txt"
        outside.write_text("outside")
        self.output.unlink()
        self.output.symlink_to(outside)
        self.rejected("escapes phase")
        self.output.unlink()
        target = self.logs / "ignored.log"
        target.write_text("target")
        self.output.symlink_to(target)
        self.data["checks"][0]["files"][0]["sha256"] = self.hash(target)
        (self.repo / ".gitignore").write_text("*.log\n")
        self.rejected("ignored and untracked")

    def test_not_exercised_is_never_counted_as_pass(self):
        entry = self.data["checks"][0]
        entry.update(status="NOT EXERCISED", reason="fixture unavailable", files=[])
        self.save()
        self.assertEqual(CHECK.validate(self.manifest, self.repo),
                         {"PASS": 0, "FAIL": 0, "NOT EXERCISED": 1})
        del entry["reason"]
        self.rejected("reason")

    def test_executed_results_need_output_and_failures_remain_failures(self):
        entry = self.data["checks"][0]
        entry["status"] = "FAIL"
        self.save()
        self.assertEqual(CHECK.validate(self.manifest, self.repo)["FAIL"], 1)
        for status in ("FAIL", "PASS"):
            entry.update(status=status, files=[])
            self.rejected("needs retained output")

    def test_artifact_and_invalid_shapes(self):
        with self.assertRaisesRegex(CHECK.InvalidEvidence, "artifact does not match"):
            CHECK.validate(self.manifest, self.repo, expect_artifact="b" * 64)
        for key, value in (("version", True), ("checks", []), ("checks", [None])):
            with self.subTest(key=key, value=value):
                original = self.data[key]
                self.data[key] = value
                self.rejected("version|checks|object")
                self.data[key] = original
        self.data["checks"][0]["status"] = ["PASS"]
        self.rejected("invalid status")

    def test_zero_executed_tests_rejected_on_pass(self):
        cases = [
            ("rust", "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored\n"),
            ("python", "\n----------------------------------------------------------------------\nRan 0 tests in 0.000s\n\nOK\n"),
            ("node", "TAP version 13\n# tests 0\n# pass 0\n# fail 0\n"),
        ]
        for label, body in cases:
            with self.subTest(runner=label):
                self.output.write_text(body)
                self.data["checks"][0]["files"][0]["sha256"] = self.hash(self.output)
                self.rejected("executed 0 tests")

        # Multi-target Rust output with at least one executed passing test passes.
        self.output.write_text(
            "running 0 tests\ntest result: ok. 0 passed; 0 failed\n"
            "running 2 tests\ntest result: ok. 2 passed; 0 failed\n"
        )
        self.data["checks"][0]["files"][0]["sha256"] = self.hash(self.output)
        self.save()
        self.assertEqual(CHECK.validate(self.manifest, self.repo)["PASS"], 1)

        # Explicit --no-run or allow_zero_tests permits zero-test logs.
        self.output.write_text("running 0 tests\ntest result: ok. 0 passed; 0 failed\n")
        self.data["checks"][0]["files"][0]["sha256"] = self.hash(self.output)
        self.data["checks"][0]["command"] = "cargo test --no-run"
        self.save()
        self.assertEqual(CHECK.validate(self.manifest, self.repo)["PASS"], 1)

        self.data["checks"][0]["command"] = "cargo test named_test"
        self.data["checks"][0]["allow_zero_tests"] = True
        self.save()
        self.assertEqual(CHECK.validate(self.manifest, self.repo)["PASS"], 1)

    def test_sibling_manifest_conflict_rejected_while_carry_forward_allowed(self):
        # Carry-forward referencing the exact same path + sha256 is valid.
        r2_manifest = self.logs / "R2.evidence.json"
        r2_data = json.loads(json.dumps(self.data))
        r2_data["round"] = "R2"
        r2_manifest.write_text(json.dumps(r2_data))
        self.assertEqual(CHECK.validate(r2_manifest, self.repo)["PASS"], 1)

        # Overwriting the same path with new contents conflicts with R1's recorded hash.
        self.output.write_text("overwritten in R2\n")
        r2_data["checks"][0]["files"][0]["sha256"] = self.hash(self.output)
        r2_manifest.write_text(json.dumps(r2_data))
        with self.assertRaisesRegex(CHECK.InvalidEvidence, "conflicts with sibling manifest R1.evidence.json"):
            CHECK.validate(r2_manifest, self.repo)

    def test_aggregate_modes_and_cli_exit_status(self):
        self.assertEqual(CHECK.manifests(self.repo, False), [self.manifest])
        self.assertEqual(CHECK.manifests(self.repo, True), [])
        self.run_git("add", ".")
        self.assertEqual(CHECK.manifests(self.repo, True), [self.manifest])
        with contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(CHECK.main(["--repo", str(self.repo), "--tracked-manifests",
                                         "--require-tracked"]), 0)
        self.assertIn('"PASS": 1', output.getvalue())
        self.output.write_text("stale")
        with contextlib.redirect_stderr(io.StringIO()) as errors:
            self.assertEqual(CHECK.main(["--repo", str(self.repo), "--tracked-manifests"]), 1)
        self.assertIn("hash mismatch", errors.getvalue())

    def test_archival_move_keeps_relative_evidence_valid(self):
        destination = self.repo / "plan/.archived/topic"
        destination.parent.mkdir()
        (self.repo / "plan/topic").rename(destination)
        manifest = destination / "phases/p01/docs/logs/R1.evidence.json"
        self.assertEqual(CHECK.validate(manifest, self.repo)["PASS"], 1)

    def test_checkout_alias_is_supported_but_internal_directory_links_are_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            alias = Path(temporary) / "checkout"
            alias.symlink_to(self.repo, target_is_directory=True)
            manifest = alias / self.manifest.relative_to(self.repo)
            self.assertEqual(CHECK.validate(manifest, self.repo)["PASS"], 1)
        link = self.records / "linked-logs"
        link.symlink_to(self.logs, target_is_directory=True)
        self.data["checks"][0]["files"][0]["path"] = "linked-logs/R1-tests.txt"
        self.rejected("symlinked evidence directory")

    def test_snapshot_manifest_and_diff_from_on_uncommitted_tree(self):
        snapshot_sh = SCRIPTS_DIR / "snapshot.sh"
        if not snapshot_sh.is_file():
            self.skipTest("snapshot.sh not adjacent to standalone repo evidence checker")
        self.run_git("config", "user.email", "test@example.com")
        self.run_git("config", "user.name", "Test")
        (self.repo / "src.txt").write_text("v1\n")
        self.run_git("add", "src.txt")
        self.run_git("commit", "-q", "-m", "init")

        # Round 1 uncommitted edits: modify src.txt, add extra.txt
        (self.repo / "src.txt").write_text("v2\n")
        (self.repo / "extra.txt").write_text("added\n")
        r1_snap = self.logs / "R1.snapshot.json"
        out1 = subprocess.check_output(
            ["bash", str(snapshot_sh), "--manifest", str(r1_snap), "plan/topic/phases/p01/docs"],
            cwd=self.repo, text=True,
        )
        # Digest without --manifest must match identically.
        out1_plain = subprocess.check_output(
            ["bash", str(snapshot_sh), "plan/topic/phases/p01/docs"],
            cwd=self.repo, text=True,
        )
        self.assertEqual(out1, out1_plain)
        self.assertTrue(r1_snap.is_file())

        # Round 2 uncommitted edits: modify src.txt again, revert extra.txt, add new2.txt
        (self.repo / "src.txt").write_text("v3\n")
        (self.repo / "extra.txt").unlink()
        (self.repo / "new2.txt").write_text("r2\n")
        out2 = subprocess.check_output(
            ["bash", str(snapshot_sh), "--diff-from", str(r1_snap), "plan/topic/phases/p01/docs"],
            cwd=self.repo, text=True,
        )
        self.assertIn("changed_since_prev:", out2)
        self.assertIn("  M src.txt", out2)
        self.assertIn("  R extra.txt", out2)
        self.assertIn("  A new2.txt", out2)


if __name__ == "__main__":
    unittest.main()
