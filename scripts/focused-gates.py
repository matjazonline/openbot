#!/usr/bin/env python3
"""Map changed paths to required fast repository gates and sibling focused test hints."""

from __future__ import annotations

import argparse
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def changed_paths(repo: Path, base: str | None) -> list[str]:
    paths: set[str] = set()
    if base:
        out = subprocess.check_output(
            ["git", "-C", str(repo), "diff", "--name-only", base], text=True
        )
        paths.update(line.strip() for line in out.splitlines() if line.strip())
    else:
        for cmd in (
            ["diff", "--cached", "--name-only", "HEAD"],
            ["diff", "--name-only"],
            ["ls-files", "--others", "--exclude-standard"],
        ):
            out = subprocess.check_output(["git", "-C", str(repo), *cmd], text=True)
            paths.update(line.strip() for line in out.splitlines() if line.strip())
    return sorted(paths)


def added_or_renamed_rust_files(repo: Path, base: str | None) -> bool:
    args = ["diff", "--name-status", "--diff-filter=AR"]
    if base:
        args.append(base)
    else:
        args.append("HEAD")
    out = subprocess.check_output(["git", "-C", str(repo), *args], text=True)
    for line in out.splitlines():
        parts = line.split("\t")
        if any(p.startswith("src/") and p.endswith(".rs") for p in parts[1:]):
            return True
    if not base:
        untracked = subprocess.check_output(
            ["git", "-C", str(repo), "ls-files", "--others", "--exclude-standard"],
            text=True,
        )
        if any(p.startswith("src/") and p.endswith(".rs") for p in untracked.splitlines()):
            return True
    return False


def compute_gates(paths: list[str], rust_file_structure_changed: bool = False) -> tuple[list[tuple[str, list[str]]], list[str]]:
    """Return (fast_gate_commands, focused_test_reminders) for the given repo-relative paths."""
    gates: list[tuple[str, list[str]]] = []
    seen_gates: set[str] = set()
    hints: list[str] = []
    seen_hints: set[str] = set()

    def add_gate(name: str, cmd: list[str]) -> None:
        if name not in seen_gates:
            seen_gates.add(name)
            gates.append((name, cmd))

    def add_hint(text: str) -> None:
        if text not in seen_hints:
            seen_hints.add(text)
            hints.append(text)

    for p in paths:
        if Path(p).name == "AGENTS.md":
            continue
        if p.startswith(("src/application/", "src/domain/", "src/adapters/protocols/", "src/adapters/smtp/")):
            add_gate("Transport abstraction boundary", ["bash", "scripts/transport-boundary-check.sh"])
        if p.startswith((
            "src/adapters/integrations/",
            "src/application/integrations/",
            "src/domain/integrations/",
            "docs/vault-integrations.md",
            "docs/gmail-workflows.md",
            "src/infra/config.rs",
            ".env.example",
        )):
            add_gate("Integration boundary", ["python3", "scripts/integration-boundary.py"])
            add_gate("Integration documentation", ["python3", "scripts/check-integration-docs.py"])
        if p.startswith(("src/application/workflow/", "src/adapters/workflow_", "samples/")):
            add_gate("Workflow sample boundary", ["python3", "scripts/workflow-sample-boundary.py"])
        if p.startswith(("src/adapters/http/pages/", "assets/app.css")):
            add_hint("Pages/CSS touched: run `npm run build:css` check (`assets/app.css`), `cargo test --locked --offline --lib no_page_reaches_for_a_class_daisyui_5_removed`, and affected browser harness (desktop + <48rem phone, both themes).")
        if p.startswith("src/adapters/http/routes/"):
            add_hint("HTTP routes touched: run `every_workspace_write` and cross-tenant valid-foreign-ID route tests for new/modified routes.")
        if p.startswith(("migrations/", "src/adapters/persistence/")):
            add_hint("Persistence/schema touched: run `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets` and DB-backed tests with `DATABASE_URL` set.")
        if "channel" in p and p.startswith(("src/adapters/persistence/", "src/application/", "migrations/")):
            add_hint("Channel/desk persistence touched: include sibling polymorphic `room_` tests alongside desk tests.")
        if p.endswith(".evidence.json") and "/logs/" in p:
            add_gate("Retained workflow evidence", ["python3", "scripts/check-workflow-evidence.py", "--available-manifests"])
        if p.startswith(("scripts/check.sh", "scripts/check-support.sh", "scripts/tests/")):
            add_gate("Runner test coverage", ["python3", "scripts/tests/check-runner.py"])
        if p.startswith("services/attribution/"):
            add_hint("Attribution service touched: run `services/attribution/scripts/verify.sh` inside services/attribution/.")
        if p.startswith("services/memory/"):
            add_hint("Memory service touched: run `services/memory/scripts/extracted-build.sh`.")

    if rust_file_structure_changed:
        add_hint("Added/moved Rust source file(s): run `cargo test --locked --offline --test source_modules`.")

    return gates, hints


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", help="Git ref to diff against (defaults to working tree vs HEAD)")
    parser.add_argument("--files", nargs="*", help="Explicit repo-relative paths instead of git diff")
    parser.add_argument("--run-fast", action="store_true", help="Execute matched fast script gates")
    args = parser.parse_args(argv)

    if args.files is not None:
        paths = sorted(args.files)
        rust_changed = False
    else:
        paths = changed_paths(ROOT, args.base)
        rust_changed = added_or_renamed_rust_files(ROOT, args.base)

    gates, hints = compute_gates(paths, rust_changed)
    if not gates and not hints:
        print("No path-triggered repository gates matched.")
        return 0

    if gates:
        print("Fast repository gates:")
        for name, cmd in gates:
            print(f"  - {name}: {' '.join(cmd)}")
    if hints:
        print("Focused test reminders:")
        for hint in hints:
            print(f"  - {hint}")

    if args.run_fast and gates:
        failed = False
        for name, cmd in gates:
            print(f"\n==> {name}")
            result = subprocess.run(cmd, cwd=ROOT)
            if result.returncode != 0:
                failed = True
        return 1 if failed else 0
    return 0


if __name__ == "__main__":
    sys.exit(main())
