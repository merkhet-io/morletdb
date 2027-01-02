# Bounded alignment refinement (#791)

Development control on the already published [#156 signals](../grid_offsets/PROTOCOL.md).
Commit this protocol before the sweep. No held-out signals or changes to the search contract.
The question is how often a limited number of raw rereads can recover the top result
of a denser grid. This gallery is too small to estimate field or ANN recall.

## Paired settings

Use all six signal and duration pairs, all 2,048 placements and the original seeds.
Keep the same three distractors and the same 4,096-sample query and windows.
Rank by ascending v1 distance, recording ID (target last), then start. Count a hit
when the first result is on the target trace and contains the planted midpoint
in its half-open interval.

1. Store the stride-2,048 grid, three windows in each of four recordings. Use
   query precision and encoded then decoded stored envelopes as in #156.
2. Select the first 1, 2, 5 or all 12 coarse windows by exact score. Run two
   selection rules, lag fraction 0.075 (30 steps) and 0.15 (61 steps). Count
   a coarse window once, without suppression or a per-recording quota.
3. For each selected start on every recording, propose starts displaced by
   −1,024, −512, +512 and +1,024 samples. Reject incomplete windows. Deduplicate
   by recording and start. Use the same rule for targets and distractors.
   Recompute v1 from each raw slice, including float16 storage rounding.
   Keep all original coarse windows. **Final scoring always uses 0.075**,
   so the wider first pass changes only which neighborhoods are examined.
   No step may use the target identity or aligned start to select candidates.
4. Compare with exhaustive scoring on the stride-512 grid at 0.075. Expanding
   all 12 must reproduce the exact winning recording and start in every case.
   Also check the unrefined coarse and dense hit counts against #156.

## Report

Per signal, duration, selector and budget, record the initial and final top-1
hits, wins gained and lost against the default coarse ranking, exact dense winner
agreements, dense hits lost, and wins on dense misses. Separately count placements
where the candidate set contains at least one target start within 300 samples
of the ideal start. This is a geometric diagnostic, not a guarantee of rank.
Report the total number of distinct extra starts and the corresponding uncoalesced
raw sample bytes (4,096 binary64 values each). The exhaustive controls and any
cross-setting caching are excluded from this logical cost.

Independently verify using NumPy. Keep both benefits and regressions. Use the
results to decide which settings merit further testing. Any change to defaults
requires a separate frozen study with independent labels, realistic candidate
budgets, exclusions, retention, absent events, ANN retrieval and database costs.
