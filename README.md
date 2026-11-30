# RIFT

RIFT runs a native LP/MILP solver and a Codex session against the same frozen MPS model. A deterministic controller checks solutions in the original variable space, combines bounds with explicit provenance, and records its decisions for replay.

The [v0.1 engineering specification](https://chatgpt.com/s/t_6b0d6d7c89ec8191873505749c57e566) describes the runtime, security policies, and release requirements.

## Native backends

The default worker target is HiGHS. Build the open and commercial adapters with their Cargo features and configure their dynamic library locations as needed.

```sh
cargo build --locked -p rift -p rift-workers --features rift-workers/scip,rift-workers/gurobi,rift-workers/copt
target/debug/rift backends
```

| Worker | SDK library override |
| --- | --- |
| HiGHS | RIFT_HIGHS_LIBRARY |
| SCIP | RIFT_SCIP_LIBRARY |
| Gurobi | RIFT_GUROBI_LIBRARY |
| COPT | RIFT_COPT_LIBRARY |

Each override takes an absolute library path. Install commercial SDKs under your own license. To use a dedicated COPT license directory, set COPT_LICENSE_DIR to that directory. [COPT installation guide](https://guide.coap.online/copt/en-doc/install.html)

Run the installed SDK checks with the following command.

```sh
cargo test --locked -p rift --test native -- --ignored --nocapture
```

## Mathematical core

The core crate is solver-independent and can be built and tested on its own.

```sh
cargo test --locked -p rift-core
```

To exercise the parser on the official 240-instance benchmark, extract the MPS files from the benchmark archive and point the regression test at those files and the v2 instance list. [MIPLIB 2017 downloads](https://miplib.zib.de/download.html)

```sh
RIFT_MIPLIB_DIR=/path/to/instances \
RIFT_MIPLIB_SET=/path/to/benchmark-v2.test \
cargo test --release --locked -p rift-core --test miplib -- --ignored
```
