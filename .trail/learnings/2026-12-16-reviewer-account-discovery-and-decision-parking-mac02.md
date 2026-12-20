---
title: Reviewer account discovery and decision parking must agree on when an assignment follows live roles
author: Mac02
date: 2026-12-16
branch: review-code
id: l-c0f50729
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/workflow/reviewer_accounts.rs
  - src/adapters/persistence/workflow/follow_reviewers/mod.rs
  - src/adapters/persistence/workflow/reviewer_resolution.rs
---

## Decided
Use the same follow-reviewer predicate during account-lock discovery and when parking a decision. A followed assignment defers its reviewer delivery work through notification events, so the discovery phase should not run the synchronous reviewer resolver.

## Tried and ruled out
Checking for a nonempty department role list during discovery worked for the original role selectors but misclassified the managed learning reviewer selector. The ordinary resolver refused that selector. A shipped pass finished its review rule and left the review job pending without creating a decision. A trace of the isolated worker reproduction showed repeated account discovery and no wait insertion, even though the manager query found a person.

## Watch out
A reviewer selector changes both the prelock and park contracts. Test by driving an actual workflow until it parks for human review, including a department with one eligible manager. A direct reviewer lookup or a compiled catalogue will miss disagreement between the two paths.

In the code: src/adapters/persistence/workflow/reviewer_accounts.rs gathers BusinessPurpose hints; src/adapters/persistence/workflow/follow_reviewers/mod.rs owns enabled; src/adapters/persistence/workflow/reviewer_resolution.rs is the synchronous resolver.
