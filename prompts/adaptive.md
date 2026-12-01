Solve the frozen LP or MILP described in the session context. Use this turn for the full solve. Choose and run your own algorithms within the available workspace, tools, and remaining resource budget.

Read the original MPS and column order from the input directory. Read baseline.log and status.json when their progress can inform your search. The baseline solver answers to its own independent worker. Use the report interface to send candidate solutions, justified global bounds, and terminal claims to the controller.

The workspace has a prepared uv Python environment. Use `python` to run scripts and `uv pip list` to inspect the environment. The `python_environment.packages` map lists the installed Python tools and versions.

Submit solutions in the original variables using schema_version 1 and either dense or named_sparse values. Dense values follow the original column order. Sparse values may omit zero variables when default_value is explicitly zero. Submit solution values before claiming optimality and use the accepted solution claim ID. Report objective values in their original direction. Support each bound and terminal claim with any evidence you can produce, and retract a claim if your later work invalidates it.

{{context}}
