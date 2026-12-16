# Positorium Beta Operations

For installation and a first verified query, start with
[Getting started](../GETTING_STARTED.md). This document covers the operational
contract after the server is running.

## Configuration

Copy `positorium.json` beside the native `positorium` binary. The default binds
the trusted HTTP service to loopback, opens `positorium.store`, and executes the
configured Traqula startup file. Persistence and destructive recreation are
separate booleans; recreation defaults to false. Invalid values, unreadable
startup scripts, failed replay, unsupported formats, and bind failures stop
startup. A non-loopback bind remains unauthenticated and is not safe Internet
exposure.

## HTTP response compression

The native server can compress JSON from `/v1/query` and `/v1/terrain` and
optionally compress server-sent events (SSE). Set these keys in
`positorium.json` or use the corresponding Rust `ServerConfig` fields.

| Configuration key | Rust field | Default | Effect |
| --- | --- | --- | --- |
| `http_compression` | `compression` | `true` | Enable response compression. Setting this to `false` also disables SSE compression. |
| `http_compression_min_bytes` | `compression_min_bytes` | `1024` | Minimum serialized JSON size in bytes. Use `0` to include small responses. |
| `http_compression_sse` | `compression_sse` | `false` | Enable compression for SSE regardless of the JSON size threshold. |

Use `curl --compressed` to advertise supported encodings and decode the
response. The server honors `Accept-Encoding` quality weights and prefers
`zstd` over `gzip` on a tie. Both use level 1. Clients that omit the header
or send it empty receive uncompressed data. If a client rules out uncompressed
data with `identity;q=0`, the server will compress even a small JSON response
when a compatible encoding is available.

The server checks compatibility **before executing any command**. If no
permitted encoding is available, it returns an empty HTTP `406`. For example,
with the defaults, a streaming search that requires gzip will be rejected
even if the script begins with a write. A script with no result sets always
returns JSON, including when `stream` is `true`.

Compressed SSE uses one continuous stream per response. The server flushes
metadata, the first row of each result set, warnings, errors, result-set
boundaries and completion immediately. It flushes subsequent rows after
16 KiB of uncompressed data or 10 ms with pending data, whichever comes first.
For interactive use, ensure any proxy in front of the server forwards chunks
as they arrive. With curl, add `--no-buffer` to display events as they arrive.

## Backup and inspection

Stop the writer before offline maintenance. Create a validated physical backup:

```text
positorium-store backup positorium.store backup.store
```

The destination must not exist. The tool copies only the committed prefix,
writes the manifest last, and validates the result. It never truncates or edits
the source. Inspect or create a stable logical dump with:

```text
positorium-store inspect positorium.store
positorium-store dump positorium.store export.jsonl
```

Keep physical backups and logical exports outside the live store directory.

The physical backup unit is the manifest, lock target, and every log byte through
the manifest-recorded committed length. Copying only a log file or copying past
that length is not a valid backup procedure.

## Restore and transfer

Restore a physical backup by configuring the server to open the retained backup
directory while no other process owns it. Import a logical export into a new
store and retain the generated collision-free identity map:

```text
positorium-store import export.jsonl restored.store identity-remap.json
```

Import never writes into an existing destination and never preserves foreign
non-built-in local identifiers. The exact formats and built-in identity exception
are specified in [TRANSFER.md](../reference/TRANSFER.md).

## Migration and compatibility

Store format 1.0 is the first published persistence format. No SQLite importer or
prototype migration exists because no release used SQLite (D031). Future breaking
store migrations must write and validate a new store beside the source, retain the
old store for rollback, and provide the direct or stepwise logical-data path in
the release notes. Independent API/language/wire versions and the 0.x policy are
listed in [CONTRACTS.md](../reference/CONTRACTS.md).

## Durability, failures, and shutdown

Each semicolon-delimited `add role` or `add posit` command is one atomic batch.
An `and assert` suffix persists its target and assertion envelopes in that same
batch. A standalone `search ... or add posit ...` can return an existing match
from a snapshot. The writer confirms a miss against the current store before
creating the fallback and its optional assertions in one atomic batch.
For a persistent store, success is returned only after the records and Commit
frame are flushed, the replacement manifest is flushed and renamed, and the
required directory entries are synchronized. A multi-posit command is all or
nothing. Earlier successful commands remain committed if a later command fails.

Read-only Traqula scripts use a consistent view for the entire request, including
SSE. New readers can use the latest published view while a mutation script is
running. Once that script exits, new readers see its completed commands. For a
streaming mutation script, use its terminal event to sequence a follow-up read.
Views share stored records and unchanged index data. Long-running reads can
retain older index data while new writes commit.

Each in-flight unconditional append script holds its expanded candidates until
commit. Batch size and the number of concurrent ingest requests both affect
peak memory. The query workspace budget excludes mutation staging.

If a log or manifest write has an uncertain outcome, the active writer becomes
fail-closed and rejects further writes. Restart the process: writable recovery
replays the manifest's committed prefix and truncates only bytes after it.
Corruption or truncation inside committed history is fatal and is never repaired
in place. Restore a verified backup or import a logical export instead.

Graceful server shutdown stops accepting work and flushes the database before
returning. Treat an unsuccessful shutdown as an unclean stop and inspect the
store before relying on it operationally.

## Trusted interface and resource limits

The HTTP beta is unauthenticated and intended for trusted local clients. It
binds to `127.0.0.1` by default. Exact loopback CORS origins may be configured;
wildcard origins are rejected. A non-loopback bind does not make the service
safe for Internet exposure.

Defaults and hard boundaries are:

| Resource | Default | Hard maximum |
| --- | ---: | ---: |
| Request body | 1 MiB | 16 MiB |
| Script commands | 1,000 | 1,000 |
| Execution time | 5 seconds | 30 seconds |
| Rows per search | 100,000 | 100,000 |
| Query work units per script | 20,000,000 | 20,000,000 |
| Live accounted query workspace | 256 MiB | 256 MiB |
| Complete storage frame | 16 MiB | 16 MiB |

`timeout_ms` may lower the configured deadline but cannot raise it. Buffered and
SSE responses expose actual row truncation through `limited`. Timeouts and
cancellation are cooperative and never publish a command that failed before its
durable commit.

`ServerConfig::max_query_work_units` and `max_query_memory_bytes` can lower the
built-in query caps. The native server reads the same caps from
`http_max_query_work_units` and `http_max_query_memory_bytes` in `positorium.json`;
configured caps must be positive. Requests can lower them further:

```json
{
  "traqula_version": 1,
  "script": "search [*, ?value, *] return ?value limit 100;",
  "query_limits": {
    "max_work_units": 1000000,
    "max_memory_bytes": 67108864
  }
}
```

Omitted or null individual limits use the server cap; larger values are clamped
to it. Zero is a valid request cap. Work accumulates across searches; workspace
reservations are released between operators and searches. Workspace accounting
excludes database storage, parsing/planning, mutation staging, and collected
output buffers; it does not cap process RSS. See the
[budget contract](../reference/TRAQULA.md#execution-budgets) for the accounting
model and exclusions.

Budget exhaustion returns HTTP `413` for buffered requests. An already-open
SSE response emits an `error` event followed by `end` with `status: "error"`;
previously delivered rows are partial results. The failed search cannot run its
`or add` fallback, and later commands do not execute. Earlier committed commands
are retained.

## Release artifacts

Tags matching `vMAJOR.MINOR.PATCH` (including prerelease suffixes) build stable
Rust binaries for Linux x86-64, Linux ARM64, macOS Apple Silicon, and Windows x86-64. GitHub
Releases contain generated change notes, an archive per platform, and a SHA-256
file for each archive. Each archive contains the two native binaries, the
default configuration, its empty Traqula startup script, licenses, and this
documentation tree. CI starts and queries the archived server. On Unix it also
backs up the resulting store and inspects the backup using the archived
`positorium-store` binary. The CI run for a pull request or the default branch
also provides the `positorium-linux-aarch64` artifact with its checksum.

The modeling and maintenance recipes in [COOKBOOK.md](COOKBOOK.md) complement
these procedures; normative transfer details remain in
[TRANSFER.md](../reference/TRANSFER.md).
