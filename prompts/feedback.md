# Controller · Feedback on Mathematical Results

The Controller produced the structured feedback below. It covers rejected or retracted claims, verification results for feasible solutions, the current effective bounds, and diagnostics:

```json
{{feedback_json}}
```

Handle this feedback first, then return to the most valuable solving work.

- If a candidate solution failed verification against the original model, repair it based on the actual constraint violations, variable bounds, integrality, or mapping problems. Recompute the original objective, then submit the corrected candidate.
- If a lower or upper bound conflicts with a verified primal feasible solution, recheck the objective sense, objective offset, numerical precision, equivalence of any reformulation, search coverage, relaxation or pruning conditions, and the actual solver status. Do not resolve the conflict by loosening tolerances, hiding solutions, changing the model, or simply clipping the wrong bound.
- If an infeasibility or unboundedness claim was refuted, retract every related claim that is not yet retracted and rests on the same wrong assumption. A retracted claim can no longer serve as valid evidence.
- Resubmit a global bound or closing claim only after you have new, valid justification for it. Keep verified feasible solutions and derivations that are still correct. There is no need to restart every experiment indiscriminately.

A rejection or retraction from the Controller is a formal state update. Reread the current effective state and favor approaches that can still close the gap. You do not need to write a long explanation in response to feedback. Fix the problem and submit actual results.
