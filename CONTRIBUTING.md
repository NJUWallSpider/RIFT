# Contributing to RIFT

For a bug report, use the English or Chinese [issue form](https://github.com/NJUWallSpider/RIFT/issues/new/choose). Give the version, platform, backend, a redacted command, what you expected and what happened. If useful, include a tiny synthetic model you can share. Remove model data, paths, credentials and conversation content from diagnostics. Keep private models, complete sessions and logs off public issues. [Report a security issue privately](SECURITY.md)

Maintainers review new reports and failed checks first, prioritizing incorrect conclusions, lost data and broken default installations. Link duplicates and turn confirmed regressions into tests with both language paths where relevant. Review slow tests, package size and dependency updates weekly. Validate solver, Codex protocol, Python and Lean changes separately.

报告问题时请说明版本、平台、后端、脱敏命令、预期和实际结果。可附可公开的最小合成示例。请勿上传私有模型、完整日志、对话、令牌或登录信息。安全问题请按 [SECURITY.md](SECURITY.md) 私下报告。

## Develop locally

Use the repository's Rust toolchain and install the shared GMP and zlib development libraries. Integration tests use a stable `uv >=0.11.23,<0.15.0` on `PATH`. [Build prerequisites](docs/installation.md#build-from-source)

```sh
python3 scripts/release-files.py
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features
```

After building the test fixtures, run `uv run --no-project --python 3.12 scripts/check-results.py target/debug`. This isolates the test-only JSON Schema validator from the solver environment. It checks v3/v4 compatibility, the [batch example](examples/read-results.py), persisted bytes, exports and final JSONL objects. The controller tests also check cross-field relationships that schema validation alone cannot establish.

Test the interactive UI and the offline import queue with `python3 -B scripts/test-live.py target/debug` and `python3 -B scripts/test-imports.py`. The display tests use temporary profiles and local fixtures. With a built Lean project and `RIFT_MATHLIB_PACKAGES` and `RIFT_LEAN_PREFIX` set, run `python3 -B scripts/test-publication.py target/debug` to check text, JSON and JSONL delivery during a cache lock. Add `--timeout` to exercise the full 120-second timeout. Rebuild with `cargo build --locked -p rift --features test-fixtures --bins` first if a later build replaced the fixture CLI.

Build a package from the checkout with `bash scripts/package.sh`. With the package's dependencies installed, use its matching Workers for the native integration test.

```sh
RIFT_TEST_BACKENDS=highs RIFT_WORKER_DIR=/absolute/path/to/rift/bin \
  cargo test --locked -p rift --test native -- --ignored --nocapture
```

Exercise fixed and free MPS round trips in separate processes. SCIP and HiGHS can ship incompatible C++ runtimes on Linux. Select one SDK at a time, matching the installed Workers.

```sh
for sdk in highs scip; do
  cargo test --locked -p rift-workers --lib --features scip "differential::${sdk}_mps" -- --ignored --exact
done
```

For the full MIPLIB parser regression, extract the official Benchmark v2 archive and use its test list. [MIPLIB downloads](https://miplib.zib.de/download.html)

```sh
RIFT_MIPLIB_DIR=/absolute/path/to/instances \
RIFT_MIPLIB_SET=/absolute/path/to/benchmark-v2.test \
  cargo test --release --locked -p rift-core --test miplib -- --ignored
```

A pull request should explain the behavior it changes and how you checked it. For changes to mathematical claims or termination, include the input, expected status and trust fields, and the reason the conclusion is valid. Update the relevant example or guide when a public interface changes.

## Prepare a release

Keep the Cargo workspace, Python project, lockfiles, software citation, and release documentation in sync. Run `python3 scripts/release-files.py` to check the manifest, local links and versions. Run `python3 scripts/release-files.py --check DIR` on both unpacked archives. Exercise installation, upgrade, rollback and removal with `bash scripts/test-install.sh NEW_ARCHIVE_DIR NEW_TEMP_DIR PREVIOUS_ARCHIVE_DIR`. Also check the offline demo, a fresh profile, an existing cache, real Workers and Lean Replay. When a hosted Linux runner skips unprivileged isolation, run those tests on a compatible host before publishing. Add an entry for that version to the changelog. A manual run of the Release workflow builds and checks both targets. Pushing the matching `v<version>` tag creates a draft release with the two archives and `SHA256SUMS`. Review the notes, files, and checksums before publishing the draft. Record any migration, limitations and rollback steps. After publication download the public assets and recheck their digests. [Changelog](CHANGELOG.md) · [Release workflow](https://github.com/NJUWallSpider/RIFT/actions/workflows/release.yml)

At public launch, enable private vulnerability reporting and verify that the reporting form is available. [Security policy](SECURITY.md)
