# Positorium documentation

Start with [Getting started](GETTING_STARTED.md) if you are installing or
evaluating the beta. The documents below separate practical guidance from the
contracts that define compatibility and the design record used by maintainers.

## Guides

| Document | Use it for |
| --- | --- |
| [Getting started](GETTING_STARTED.md) | Install, run, query, restart, troubleshoot, and report beta feedback |
| [Rust](guides/RUST.md) | Embed the crate, open a store, bind application data and read query results |
| [Python](guides/PYTHON.md) | Install the native package, embed a database, bind typed parameters, and consume lossless results |
| [The Blackthorn Ruby](guides/BLACKTHORN_CASE.md) | Run an interactive detective story showcasing contradictions, retractions, classifications, and Terrain |
| [Operations](guides/OPERATIONS.md) | Configuration, durability, backup, restore, failure handling, and resource limits |
| [Cookbook](guides/COOKBOOK.md) | Worked modeling, correction, assertion, identification, backup, and transfer recipes |
| [Website](../website/README.md) | Build and upload the static homepage, WASM playground, and full Query Studio |

## Reference

| Document | Contract |
| --- | --- |
| [Traqula](reference/TRAQULA.md) | Language grammar and query semantics |
| [Core model](reference/MODEL.md) | Identity, literal, temporal, snapshot, and classification semantics |
| [Contracts](reference/CONTRACTS.md) | Independent versions and compatibility policy |
| [Storage](reference/STORAGE.md) | Append-only store format and recovery rules |
| [Transfer](reference/TRANSFER.md) | Logical export, import, identity remapping, and physical backup |
| [Terrain](reference/TERRAIN.md) | Structural report and visualization contract |

## Design and development

| Document | Audience |
| --- | --- |
| [Theory](design/THEORY.md) | Conceptual foundations of Transitional Modeling |
| [Saved Traqula constraints](design/CONSTRAINTS.md) | Saving and revising policies, checking on demand, calendar arithmetic, and decisions delegated to people |
| [Roadmap](development/ROADMAP.md) | Completed beta gates and planned work |
| [Decisions](development/DECISIONS.md) | Accepted design decisions and rationale |
| [Extending Traqula](development/EXTEND_TRAQULA.md) | Maintainer workflow for language changes |
| [Benchmarks](development/BENCHMARKS.md) | Repeatable benchmark method and indicative baseline |
| [Terrain backend specification](development/TERRAIN_BACKEND_SPEC.md) | Historical implementation specification for the Terrain backend |

## Releases

- [0.4.0-beta.11 notes](releases/v0.4.0-beta.11.md)
- [0.3.5-beta.10 notes](releases/v0.3.5-beta.10.md)
- [0.3.4-beta.9 notes](releases/v0.3.4-beta.9.md)
- [0.3.3-beta.8 notes](releases/v0.3.3-beta.8.md)
- [0.3.2-beta.7 notes](releases/v0.3.2-beta.7.md)
- [0.3.1-beta.6 notes](releases/v0.3.1-beta.6.md)
- [0.3.0-beta.5 notes](releases/v0.3.0-beta.5.md)
- [0.2.1-beta.4 notes](releases/v0.2.1-beta.4.md)
- [0.2.0-beta.3 notes](releases/v0.2.0-beta.3.md)
- [0.1.4-beta.3 planning notes (unreleased)](releases/v0.1.4-beta.3.md)
- [0.1.4-beta.2 notes](releases/v0.1.4-beta.2.md)
- [0.1.4-beta.1 notes](releases/v0.1.4-beta.1.md)

Normative documents say so explicitly. Development plans and historical design
records are informative when they differ from an implemented, versioned
contract.
