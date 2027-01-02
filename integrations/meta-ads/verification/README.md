# R56 test evidence

Run the causal transcript checker controls from the repository root.

```sh
python3 -B integrations/meta-ads/verification/check_r56_paid.py
```

The controls cover serialized, overlapping and rollback traces. They require a pre-entry due observation, the actual query interval, the original transaction cutoff and a completed post-worker read. The negative cases reject traces whose surrounding read envelope would otherwise conceal a late or dropped query.

`r56_paid.py` is the fixture checker's importable paid-work verifier. Its snapshot check binds the query transcript to the worker's exact debit, scope and outcome. The standalone control uses synthetic traces. The corresponding timed worker and database runs remain separate.
