# Archived plans

## 27 December 2026

| Plan | Implementation | Verification |
| --- | --- | --- |
| [Workflow visualisation](workflow-visualisation/README.md) | `37908903` | All six batches accepted. The [final workflow review](workflow-visualisation/phases/workflow-visualisation/docs/REVIEW.md#wv-final-r1) passed. Repository-wide verification remains incomplete. Detailed logs are retained in Git history. |

## 26 December 2026

| Plan | Implementation | Verification |
| --- | --- | --- |
| [Google Sheets](google-sheets/README.md) | `6e7ea4d4`, `ecd4eeb1` | All five phases accepted. All 29 local Sheets tests passed. [Live Google and full-suite limitations](google-sheets/COORDINATION.md) remain. |
| [Company workflow templates](company-workflow-templates/README.md) | `7b5221a9` | All four batches reviewed. Detailed phase logs remain in Git history. |
| [Gmail and Google Calendar](gmail/README.md) | `735deef7` | All 18 synthetic journeys passed. Live Google acceptance remains unverified. |
| [Gmail fixes](fix-gmail/README.md) | `e4b89b0c` | All four batches reviewed. The [full-suite plan](../fix-full-suite/README.md) and [Doop backlog](../todo.md#doop-verification-follow-ups) track the remaining checks. |

## Earlier plans

Plans 01–04 and `fix-app` are complete. Their phase reviews, final integration acceptance, and
implementation commits in `main` were checked on 2026-11-08 before archival.

| Plan | Accepted phases | Final review | Implementation in main |
| --- | --- | --- | --- |
| [01 — Knowledge access levels](01-knowledge-access-levels/README.md) | 6 of 6 | [Whole-plan PASS](01-knowledge-access-levels/phases/p06/docs/REVIEW.md) | `411a95ef7f52e43a9f60fddb9370c1f00e50a468` |
| [02 — Autonomous agent](02-autonomous-agent/01-capability-contracts-and-storage.md) | 7 of 7 | [Combined integration PASS](02-autonomous-agent/integration/final/docs/REVIEW.md) | `2a0286dcf7eaa72e8c90d17752a26d9d09e84587` |
| [03 — Channel handles and send](03-channel-handles-send/01-contracts-and-response-ownership.md) | 7 of 7 | [Phase 07 and combined integration PASS](03-channel-handles-send/phases/p07/docs/REVIEW.md) | `4ab45555f8316ec7a8b1b64e8c05b77ff7d9a29d` |
| [04 — Autonomous agent history](04-autonomous-agent-history/01-contracts-and-conversation-identity.md) | 7 of 7 | [Publication integration PASS](04-autonomous-agent-history/integration/publication/docs/REVIEW.md) | `ace526fd8259ec53c5199ffa7555a1a99dcba58e` |
| [fix-app — Architecture and data-model fixes](fix-app/README.md) | 8 of 8 | [Final combined integration PASS](fix-app/integration/p08-main/docs/REVIEW.md) | `73799dc6ac685008d5c97f154e861d11ae15bfa0` |
| [Feedback learning](feedback-learning/README.md) | 6 of 6 | [Phase 06 acceptance](feedback-learning/COORDINATION.md#phase-directory) | `8dfd11f2` |

Final acceptance used the user's targeted-test policy. Archival does not imply a
new full-suite run, deployment, or resolution of unrelated recorded limitations.

Original plans and review evidence are preserved. Early planning statements such
as “proposed” describe their original state; the final acceptance records above
establish completion. Historical commands and absolute paths remain as recorded.
The feedback-learning archive retains the phase reviews and release summary. Its detailed logs are available in Git history.

Earlier archives remain alongside these plans: `fix-01-run-agent-query`,
`fix-02-run-child-duplicates`, `fix-03-run-board-finished-columns`, `new-board-view`,
and `workflow-foundation`.
