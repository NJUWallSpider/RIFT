# Architecture

The Controller owns one original model, one clock and one ordered event journal. Baseline and Adaptive search concurrently. Proof has an independent conversation and a read-only view of the search.

~~~mermaid
flowchart LR
  M["Frozen MPS"] --> B["Baseline"]
  M --> A["Adaptive"]
  M --> P["Proof"]
  A -->|Workspace and activity| P
  A -->|Reports| C["Controller"]
  B -->|Native claims| C
  C <-->|Original model| K["MIPLIB Checker"]
  C -->|Events and frozen goal| P
  P -->|Snapshot| V["Host VERIFT"]
  V -->|Receipt| C
  A --> S["Solver Broker"]
  P --> S
  S <-->|Authorized facts| V
  C --> R["Result and review"]
~~~

## Baseline

A separate worker loads the selected native library and reports solutions, global bounds, and status. An independently sufficient native decision takes precedence after the Controller checks admitted contradictions. The incumbent may come from any checked source.

## Adaptive

Adaptive writes programs and submits solutions, bound reports, methods, and other claims. `rift finish` closes its admission channel. Once acknowledged, it can exit while other lanes and accepted host tasks continue. Stable request IDs make retries idempotent. Reports carry bytes opened by the client. Neither channel accepts arbitrary host paths.

## Proof

The independent persistent Goal starts with the mathematical brief and pinned VERIFT skill. Proof can inspect Adaptive’s read-only workspace, filtered history, and immutable artifacts. Ordered events support incremental delivery, including repeated bounds. Proof can submit its own bound or infeasibility claim before a named goal exists. A named goal can be invalidated without cancelling independent attempts. Failed checks supply diagnostics. A strictly checked original-space witness can refute a claim.

The host Worker is independent of the conversation. It reimports the original, checks model agreement, constructs its own input, claim and policy pins, and validates the returned receipt and bundle. Each managed VERIFT verification is automatically admitted as an independent attempt. A successful host receipt goes directly to the Controller. Lean editor checks and prefetch carry no decision authority. [Verification](verification.md)

## Controller and Checker

The Controller maintains one live progress view. It tests native sufficiency independently, then tests the strongest applicable certified result against the latest checked incumbent. Before commitment it reviews already admitted events. The committed frame supplies both the terminal and JSON result. [Result semantics](result-semantics.md)

## Observer and terminal UI

Observer follows Baseline, Adaptive and Proof. Its sandbox can read the Proof workspace, filtered research log and published draft receipts. The raw Proof transcript, local state, IPC mailbox and host verification state remain outside those grants. Observer and the TUI independently consume a read-only feed of up to 32 recent host events and eight completed public Proof messages. A burst of draft checks or command output cannot displace a public explanation. Skipped host events are marked. Observer prioritizes corrections to Adaptive's argument and can quote the filtered message if a model report is missing. Formal events remain in the Controller journal. Draft events include cache hits and solver time when available. They carry no decision authority. Observer can continue reporting while accepted checks run after the agents exit. The Controller owns the mathematical state and termination decisions. The TUI displays both tracks, the active bounds, the gap, live Proof activity, and major events. The Proof view separates draft checks from the Controller's final decision. JSON and JSON Lines provide the same result provenance for automation.

## Repository map

| Crate | Responsibility |
| --- | --- |
| `rift` | CLI, dependency setup, Codex sessions, event and result persistence, terminal UI |
| `rift-core` | Controller, claim ledger, bound handling, schemas, and MIPLIB Checker integration |
| `rift-workers` | Native solver adapters and Worker protocol |

Historical settings and the evaluated commit are recorded in the [reproducibility guide](reproducibility.md).
