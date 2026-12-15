# Security policy

Use GitHub's private vulnerability reporting on the repository's Security tab. Include the affected version or commit, platform, minimal reproduction steps, the data or trust boundary affected, and any evidence needed to confirm the issue. Share vulnerabilities privately while the maintainers investigate. [Report a vulnerability](https://github.com/NJUWallSpider/RIFT/security/advisories/new)

Keep credentials, licensed SDK files, private model inputs, and proprietary logs out of reports. A synthetic MPS and redacted event excerpt are usually enough to describe the behavior.

RIFT uses remote model inference during a solve. The default `--network off` restricts Agent tools' public network access and disables web search. Model contents, tool output, and solver logs may still enter remote model context. Review the configuration and the recorded environment before using RIFT with sensitive data. [Data and tool permissions](docs/configuration.md#tool-permissions-and-remote-inference)

For result interpretation and ordinary solver discrepancies, start with the result semantics guide. [Result semantics](docs/result-semantics.md)

## Verification boundary

Adaptive and Proof have separate tool profiles and channels. Proof can inspect Adaptive’s workspace and filtered activity. Keep sensitive data out of both workspaces. The verifier receives a bounded snapshot of data and Lean sources, starts with a clean environment and keeps its signing material and cache private. Use trusted installation paths for the compiler, libraries, checker, Lean dependencies and sandbox launcher. The authoring callback is enabled only in the Proof sandbox. A draft receipt has no authority over the Controller.

The `review/` directory omits conversations and private state. It still contains the original model, potentially sensitive assignments, machine diagnostics and any supporting proof. Review it before sharing. A replay needs an independent input and the matching approved runtime. [Details](docs/verification.md)
