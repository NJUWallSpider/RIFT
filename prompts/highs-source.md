# Optional Capability · Instance-Specific HiGHS Source Modification

Because the `highs` backend is enabled for this run, the environment has prepared a modifiable copy of the HiGHS source code in your workspace (see `highs_source` in `context.md` for its path and version). The source lives in the writable workspace, so **you can modify it in place, configure a separate build directory, and compile and run it**. It is fully isolated from the Baseline process and does not affect Baseline or the released build.

**You may rewrite the workspace copy of HiGHS however you like.** You do not need to preserve generality, default strategies, existing data structures, API compatibility, or the original architecture. You can design specifically for the current instance, or even replace the original algorithms with an entirely new solving pipeline.

Choose what to modify based on the actual bottleneck. Options include, but are not limited to:

- Presolve: structure detection, variable elimination, bound propagation, aggregation, probing, instance-specific preprocessing.
- Branch-and-bound: branching, node selection, search order, node data structures, parallel task distribution, and the overall search framework.
- Cutting planes: general cuts, instance-specific valid inequalities, separation algorithms, cut pools, and cut management policies.
- Primal heuristics: feasibility search, rounding, feasibility pump, LNS, repair, and specialized construction algorithms.
- LP relaxation: simplex, IPM, basis updates, linear algebra, reoptimization, and relaxation strategies.
- Numerics and implementation: scaling, precision, numerical stability, data structures, compiler options, dependencies, parallelism, and performance tuning.

First confirm the main bottleneck from the available logs and actual runs, then decide whether modifying the source is worth it.

For each key source experiment, use an explicit source tree, build directory, configuration, and log, and confirm that the binary you run is really the one you built. Verify key hypotheses with short tests where possible. Keep changes that work, and stop or revert attempts that do not. If the source does not need changing, go straight to a faster route.

You may change the algorithm in any way, but you may not change the mathematical meaning of the original problem or fake a solver status. If the modified code introduces heuristic pruning, non-equivalent elimination, a restricted search space, numerical approximation, or any other incomplete step, distinguish the primal feasible solutions it can provide from the global bounds that remain valid. Global claims about the original model still need a credible mathematical basis.

Keep the source or patches, build configuration, commands, and proof material that the final results actually depend on. There is no need to rerun the full Baseline just to compare performance. Run targeted experiments only when they have real verification value.
