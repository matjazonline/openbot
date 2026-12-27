# ESC p03 independent review

No backward compatibility. We will reset the database when needed.

## ESC-P03-B1-AR1

**Changes required** on 2026-12-27 for [ESC-P03-B1-D1](logs/ESC-P03-B1-D1.txt) SHA-256 6686c964122f9c918ff4f3f67a41629564378a6ad78573a9420514a5c2570747. [ESC-P03-B1-F1](agent-review-findings.md#esc-p03-b1-f1), medium, affects the paired cost threshold used to choose isolation granularity. [Counterexamples](logs/ESC-P03-B1-AR1-percentiles.txt), [round note](agent-review-notes.md#esc-p03-b1-ar1) and [identity check](logs/ESC-P03-B1-AR1-check.txt). No implementation acceptance.

## ESC-P03-B1-AR2

**PASS** on 2026-12-27 for [ESC-P03-B1-D2](logs/ESC-P03-B1-D2.txt) SHA-256 be518733f2f4784ed5775c5d56cacf9ac56c01cb3c409d5d426667f73ddd1da7 amending D1 §7. [ESC-P03-B1-F1](agent-review-findings.md#esc-p03-b1-f1) resolved at the architecture gate. [Round note](agent-review-notes.md#esc-p03-b1-ar2), [paired percentile checks](logs/ESC-P03-B1-AR2-arithmetic.txt) and [identity check](logs/ESC-P03-B1-AR2-check.txt). Implementation and real measurements remain pending.

## ESC-P03-B1-AR3

**PASS** on 2026-12-27 for [ESC-P03-B1-D3](logs/ESC-P03-B1-D3.txt) SHA-256 3ca4a1ec1295cc57430fbc7729636ab114e4d04d12b35091e59f7856f2aa0b5c. Scoped final reply policy installation, controlled submission and final release. [ESC-P03-B1-F2](agent-review-findings.md#esc-p03-b1-f2) is an optional low-severity suggestion for operator verification and future browser handoff. [Round note](agent-review-notes.md#esc-p03-b1-ar3) and [identity check](logs/ESC-P03-B1-AR3-check.txt). Implementation evidence pending.

## ESC-P03-B1-AR4

**Changes required** on 2026-12-27 for [ESC-P03-B1-D4](logs/ESC-P03-B1-D4.txt) SHA-256 68374836ebecab534809e291a3d950b18657948c3b42cad7a39f25031855ac90. [ESC-P03-B1-F3](agent-review-findings.md#esc-p03-b1-f3), medium, requires a consistent service and SQL decision for a second eligible root admin. [Round note](agent-review-notes.md#esc-p03-b1-ar4) and [identity check](logs/ESC-P03-B1-AR4-check.txt). [F2](agent-review-findings.md#esc-p03-b1-f2) handoff recorded in ESC-C006 r1.

## ESC-P03-B1-AR5

**PASS** on 2026-12-27 for [ESC-P03-B1-D5](logs/ESC-P03-B1-D5.txt) SHA-256 d3c5d90af0eb7bca26e07f647633d03e8ac7087bf901112f43a8cf868dc7666c. [ESC-P03-B1-F3](agent-review-findings.md#esc-p03-b1-f3) resolved at the architecture gate for declaration, replay and SQL operator eligibility. [Round note](agent-review-notes.md#esc-p03-b1-ar5) and [identity check](logs/ESC-P03-B1-AR5-check.txt). Implementation evidence pending.

## ESC-P03-B1-AR6

**Changes required** on 2026-12-27 for [ESC-P03-B1-D6](logs/ESC-P03-B1-D6.txt) SHA-256 6ad47a4a81192e63932e444d27adb18c588da3cd90d1f19ba4822d83c14d6e28. [ESC-P03-B1-F4](agent-review-findings.md#esc-p03-b1-f4) concerns new registrations and grants on ready tenants. [ESC-P03-B1-F5](agent-review-findings.md#esc-p03-b1-f5) concerns differing policy revision histories. Both are medium. [Round note](agent-review-notes.md#esc-p03-b1-ar6) and [identity check](logs/ESC-P03-B1-AR6-check.txt). No implementation verdict.

## ESC-P03-B1-AR7

**PASS** on 2026-12-27 for [ESC-P03-B1-D7](logs/ESC-P03-B1-D7.txt) SHA-256 f81c825f87b9b074a29d3512384109ce4cf97298521387a55698f8803a7b0fa0. [ESC-P03-B1-F4](agent-review-findings.md#esc-p03-b1-f4) and [ESC-P03-B1-F5](agent-review-findings.md#esc-p03-b1-f5) resolved at the architecture gate. [Round note](agent-review-notes.md#esc-p03-b1-ar7) and [identity check](logs/ESC-P03-B1-AR7-check.txt). Implementation evidence pending.

## ESC-P03-B1-AR8

**Changes required** on 2026-12-27 for [ESC-P03-B1-D8](logs/ESC-P03-B1-D8.txt) SHA-256 3b500123ddbd563b2778488c0ffab3d1e56bad91519dea2a1a76de0c83c51590. [ESC-P03-B1-F6](agent-review-findings.md#esc-p03-b1-f6), medium, concerns changing the selected protected skill bundle through the current revision pointer. [Round note](agent-review-notes.md#esc-p03-b1-ar8) and [identity check](logs/ESC-P03-B1-AR8-check.txt). No implementation verdict.

## ESC-P03-B1-AR9

**PASS** on 2026-12-27 for [ESC-P03-B1-D9](logs/ESC-P03-B1-D9.txt) SHA-256 372e3765a56bced484eabfc47b9eef1375d6f2fdc95834eaa5b54e4ff74dedaf. [ESC-P03-B1-F6](agent-review-findings.md#esc-p03-b1-f6) resolved at the architecture gate for protected skill revision selection and append completion. [Round note](agent-review-notes.md#esc-p03-b1-ar9) and [identity check](logs/ESC-P03-B1-AR9-check.txt). Implementation evidence pending.
