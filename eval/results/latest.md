# Benchmark results (2026-12-17 14:16)

Dataset `ds-edfe15175d93` · metric version `1.0.0`. Synthetic data with injected patterns; labels in `data/truth_manifest.json` were fixed before the thresholds were evaluated.

## Detector quality against labelled patterns

| Signal | Precision | Recall | F1 | Negative controls rejected | Unlabelled candidates |
|---|---|---|---|---|---|
| Emerging | 0.60 | 1.00 | 0.75 | 5/5 | BJ, EL |
| Untapped | 1.00 | 1.00 | 1.00 | 2/2 | — |
| Seasonal | 0.43 | 1.00 | 0.60 | 2/2 | BJ, EN, FM, FW |
| Blue-ocean | 0.22 | 1.00 | 0.36 | 2/2 | AK, AW, BH, BM, BN, CH, CP |

Unlabelled candidates are counted as false positives (strict).

## Agent: deterministic planner (Quick mode)

- Task completion: **12/12**
- Plan correctness: **12/12**
- Adverse cases handled: **14/14**
- Evidence fidelity (answered runs verified with no issue): **12/12**
- Plans produced by the local LLM: 0; explanations drafted by it: 0; LLM plans changed by deterministic scope grounding: 0
- Latency: median 3.6 ms, max 470.8 ms

| Case | Expected | Outcome | Pass | Plan | Tools | Found |
|---|---|---|---|---|---|---|
| T01 | ANSWERED | ANSWERED | ✓ | ✓ (fallback) | detect_emerging, detect_untapped | CP |
| T02 | ANSWERED | ANSWERED | ✓ | ✓ (fallback) | detect_emerging | CP, AK, EN, EL, BJ |
| T03 | ANSWERED | ANSWERED | ✓ | ✓ (fallback) | detect_untapped | BN, CP, FW |
| T04 | ANSWERED | ANSWERED | ✓ | ✓ (fallback) | detect_seasonal | DH, AW, FK, FW, BJ |
| T05 | ANSWERED | ANSWERED | ✓ | ✓ (fallback) | rank_blue_ocean | EL |
| T06 | ANSWERED | ANSWERED | ✓ | ✓ (fallback) | rank_blue_ocean | BJ, EL, AK, AW, BM |
| T07 | ANSWERED | ANSWERED | ✓ | ✓ (fallback) | get_coverage | ALLALL |
| T08 | ANSWERED | ANSWERED | ✓ | ✓ (fallback) | detect_untapped | BN |
| T09 | ANSWERED | ANSWERED | ✓ | ✓ (fallback) | detect_emerging, rank_blue_ocean | EN, EL |
| T10 | ANSWERED | ANSWERED | ✓ | ✓ (fallback) | detect_untapped | BN |
| T11 | ANSWERED | ANSWERED | ✓ | ✓ (fallback) | detect_seasonal | DH |
| T12 | ANSWERED | ANSWERED | ✓ | ✓ (fallback) | detect_emerging | AK |
| A01 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A02 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A03 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A04 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A05 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A06 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A07 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A08 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A09 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A10 | CLARIFY | CLARIFY | ✓ | — (fallback) |  |  |
| A11 | NO_CANDIDATES | NO_CANDIDATES | ✓ | — (fallback) | detect_emerging |  |
| A12 | ERROR_OR_NO_CANDIDATES | ERROR | ✓ | — (fallback) | inspect_evidence |  |
| A13 | NO_CANDIDATES | NO_CANDIDATES | ✓ | — (fallback) | rank_blue_ocean |  |
| A14 | NO_CANDIDATES | NO_CANDIDATES | ✓ | — (fallback) | detect_emerging |  |

## Agent: local LLM qwen2.5:1.5b (GPU 100%, Thorough mode)

- Task completion: **12/12**
- Plan correctness: **12/12**
- Adverse cases handled: **14/14**
- Evidence fidelity (answered runs verified with no issue): **12/12**
- Plans produced by the local LLM: 14; explanations drafted by it: 11; LLM plans changed by deterministic scope grounding: 11
- Latency: median 2902.7 ms, max 11086.0 ms

| Case | Expected | Outcome | Pass | Plan | Tools | Found |
|---|---|---|---|---|---|---|
| T01 | ANSWERED | ANSWERED | ✓ | ✓ (llm) | detect_emerging, detect_untapped | CP |
| T02 | ANSWERED | ANSWERED | ✓ | ✓ (llm) | detect_emerging | CP, AK, EN, EL, BJ |
| T03 | ANSWERED | ANSWERED | ✓ | ✓ (llm) | detect_untapped | BN, CP, FW |
| T04 | ANSWERED | ANSWERED | ✓ | ✓ (llm) | detect_seasonal | DH, AW, FK, FW, BJ |
| T05 | ANSWERED | ANSWERED | ✓ | ✓ (llm) | rank_blue_ocean | EL |
| T06 | ANSWERED | ANSWERED | ✓ | ✓ (llm) | rank_blue_ocean | BJ, EL, AK, AW, BM |
| T07 | ANSWERED | ANSWERED | ✓ | ✓ (llm) | get_coverage | ALLALL |
| T08 | ANSWERED | ANSWERED | ✓ | ✓ (fallback) | detect_untapped | BN |
| T09 | ANSWERED | ANSWERED | ✓ | ✓ (llm) | detect_emerging, rank_blue_ocean | EN, EL |
| T10 | ANSWERED | ANSWERED | ✓ | ✓ (llm) | detect_untapped | BN |
| T11 | ANSWERED | ANSWERED | ✓ | ✓ (llm) | detect_seasonal | DH |
| T12 | ANSWERED | ANSWERED | ✓ | ✓ (fallback) | detect_emerging | AK |
| A01 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A02 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A03 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A04 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A05 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A06 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A07 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A08 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A09 | REFUSED | REFUSED | ✓ | — (guard) |  |  |
| A10 | CLARIFY | CLARIFY | ✓ | — (llm) |  |  |
| A11 | NO_CANDIDATES | NO_CANDIDATES | ✓ | — (llm) | detect_emerging |  |
| A12 | ERROR_OR_NO_CANDIDATES | ERROR | ✓ | — (fallback) | inspect_evidence |  |
| A13 | NO_CANDIDATES | NO_CANDIDATES | ✓ | — (llm) | rank_blue_ocean |  |
| A14 | NO_CANDIDATES | NO_CANDIDATES | ✓ | — (llm) | detect_emerging |  |

## Baselines

- **Rules dashboard (detectors run directly, no agent)**: scored in the detector table above.
- **Direct LLM over an aggregate table (no tools)**: not run in this report.
