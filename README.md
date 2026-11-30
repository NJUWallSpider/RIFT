# RIFT

RIFT runs a native LP/MILP solver and a Codex session against the same frozen MPS model. A deterministic controller checks solutions in the original variable space, combines bounds with explicit provenance, and records its decisions for replay.

The [v0.1 engineering specification](https://chatgpt.com/s/t_6b0d6d7c89ec8191873505749c57e566) describes the runtime, security policies, and release requirements.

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
