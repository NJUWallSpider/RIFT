# Contributing to RIFT

For a usage question or bug report, include the RIFT version or commit, operating system and architecture, solver backend, command, and the relevant lines from `rift doctor`. A small MPS file and a checked solution or result JSON are especially helpful. Review models and logs for sensitive material before attaching them. [Open an issue](https://github.com/NJUWallSpider/RIFT/issues/new) · [Report a security issue privately](SECURITY.md)

## Develop locally

Use the repository's Rust toolchain and install the shared GMP and zlib development libraries. Integration tests use a stable `uv >=0.11.23,<0.15.0` on `PATH`. [Build prerequisites](docs/installation.md#build-from-source)

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features
```

Build a package from the checkout with `bash scripts/package.sh`. With the package's dependencies installed, use its matching Workers for the native integration test.

```sh
RIFT_TEST_BACKENDS=highs RIFT_WORKER_DIR=/absolute/path/to/rift/bin \
  cargo test --locked -p rift --test native -- --ignored --nocapture
```

For the full MIPLIB parser regression, extract the official Benchmark v2 archive and use its test list. [MIPLIB downloads](https://miplib.zib.de/download.html)

```sh
RIFT_MIPLIB_DIR=/absolute/path/to/instances \
RIFT_MIPLIB_SET=/absolute/path/to/benchmark-v2.test \
  cargo test --release --locked -p rift-core --test miplib -- --ignored
```

A pull request should explain the behavior it changes and how you checked it. For changes to mathematical claims or termination, include the input, expected status and trust fields, and the reason the conclusion is valid. Update the relevant example or guide when a public interface changes.

## Prepare a release

Keep the Cargo workspace version, software citation, and release documentation in sync. Add an entry for that version to the changelog. A manual run of the Release workflow builds and checks both targets. Pushing the matching `v<version>` tag creates a draft release with the two archives and `SHA256SUMS`. Review the notes, files, and checksums before publishing the draft. [Changelog](CHANGELOG.md) · [Release workflow](https://github.com/NJUWallSpider/RIFT/actions/workflows/release.yml)

At public launch, enable private vulnerability reporting and verify that the reporting form is available. [Security policy](SECURITY.md)
