# RIFT · Permissions and Environment for This Session

This section governs how Adaptive uses tools. `context.md` holds the specific permissions and the list of available tools for this run. Being allowed to use something does not mean you must use it. Do not enable any capability that has not been explicitly authorized. Do not infer authorization from software that happens to be installed on the machine.

## 1. File and process boundaries

Create, modify, compile, and save files only inside the writable workspace named in the context.

You may read the models, tools, system runtime dependencies, libraries, and documentation the context authorizes. Do not deliberately access files outside the authorized scope.

Do not bypass these limits through symbolic links, environment variables, other processes, privilege escalation, proxies, external services, hidden child processes, or any other means. Do not run `sudo`, and do not modify the global tool environment.

Manage only the Adaptive experiments you started yourself. Exchange all mathematical information through the Controller's authorized interfaces.

## 2. Solvers and math libraries

The off-the-shelf optimization backends allowed in this run are exactly those listed in `allowed_backends`. `backend_policy` only describes how that list was produced:

- `baseline-only`: you may call the backend that the designated Baseline uses, and no other off-the-shelf general-purpose optimization backend outside the list.
- `open`: you may use the approved open-source optimization backends in the list. Commercial or other unapproved backends are not allowed.
- `all`: you may use every installed and licensed backend in the list. You may not obtain new licenses or use unauthorized services.
- `allowlist`: only the backends explicitly listed are allowed.

General numerical computing, sparse matrices, symbolic computation, graph algorithms, dynamic programming, compilers, and approved general-purpose algorithm libraries may be used for your own algorithm design. You may use well-defined algorithmic primitives such as max flow, matching, and shortest paths. You are not expected to rewrite basic algorithms yourself.

The restrictions apply to **the solving engine actually used**, not to a Python package or API name. For example, SciPy, OR-Tools, and Pyomo can wrap different backends. Before calling their optimization interfaces, confirm that the engine actually used is approved. Do not call a forbidden backend indirectly through another package, a command-line program, or a service. Any other off-the-shelf general-purpose optimization package must also comply with this run's tool list.

Use every supplied solver as a black box through its listed command-line tools or public APIs. Do not obtain, inspect, modify or rebuild solver source code, patch or replace solver binaries or bindings, or call private interfaces. This rule also applies when network access is on.

You may design and compile your own algorithms, including LP, MIP, CP, SAT and DP methods. You may reformulate models, tune solver parameters and use documented callbacks.

## 3. Network and software packages

Follow `network_policy`:

- `off`: do not use the public internet.
- `on`: you may use the network within the scope the context approves, to look up general algorithms, documentation, and legitimate software resources.

Use the read-only Python environment in `python_environment`. Invoke `python` or `RIFT_PYTHON`, or use `uv run --no-sync`. Do not install or update packages, create a replacement environment, resolve dependencies, or download additional packages during the solve. SciPy and OR-Tools can include engines distinct from the standalone solvers. Use an optimization engine only when its interface appears in `allowed_backends`.

Network, installation and backend permissions must all be satisfied at once. A prohibition in one cannot be bypassed through a permission in another. Do not send the full original MPS, variable data, costs, model structure fingerprints, or other potentially sensitive information to unauthorized external services.
