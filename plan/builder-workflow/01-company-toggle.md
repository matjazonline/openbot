# 01 — Company toggle for agent-authored procedures

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on [blueprint-integration-portability](../blueprint-integration-portability/README.md).
Every company carries an owner-controlled boolean setting `allow_agent_procedures` (default
`false`), exposed in Company Settings and returned in `read_unit_blueprint`. Nothing else changes
while the flag is `false`.

## Batch 01A — Company Settings toggle (`allow_agent_procedures`)

### Schema, domain, and persistence
- In the init schema (`migrations/20260817000000_init_schema.sql`, edited in place; reset the
  database), add `allow_agent_procedures boolean NOT NULL DEFAULT false` to `companies`.
- Add `pub allow_agent_procedures: bool` to `Company` (`src/domain/entities/company.rs`) and
  company update command/persistence (`src/adapters/persistence/companies.rs` /
  `src/application/use_cases/company.rs`).
- Enforce **company-owner-only** write authority (matching existing `company_settings_body` rules:
  members and non-owner admins receive `Forbidden` / read-only view).

### Company Settings UI
- Add an explicit checkbox/toggle section in `src/adapters/http/pages/company_settings.rs` and
  handler in `src/adapters/http/routes/ui_companies.rs`:
  - Label: **"Allow Agent Builder to author YAML procedures"**
  - Helper text stating clearly: off by default; when enabled, Agent Builder may propose custom
    YAML procedures in blueprints, the person approving the blueprint sees each one in full, and
    desk bindings to a procedure the Builder adds or changes start paused until a person turns
    them on.
- Ensure rejected form submissions preserve submitted toggle state cleanly without leaking other
  settings.

### `read_unit_blueprint` capability flag
- Add `capabilities: {allow_agent_procedures: bool}` to `available_on` in
  `src/adapters/persistence/workflow/provisioning_blueprint_tools.rs`, reflecting the live company
  setting, beside the connection catalog the portability plan adds.

### Focused checks (Batch 01A)
- Persistence & HTTP tests (`company_agent_procedures_toggle_`): defaults to `false` on new
  companies, owner can toggle `false → true → false`, non-owner admin/member is refused, and
  `read_unit_blueprint` reflects the live toggle value immediately.

## Exit criteria

Company owners can opt in/out of agent-authored procedures in Company Settings, the Builder sees
the setting in `read_unit_blueprint`, and existing companies see no behavioral change while the
flag is `false`.
