# Positorium Beta Contract Versions

The first published beta starts each compatibility boundary below. There is no
released SQLite, Traqula, Rust API, or wire-format predecessor to migrate. The
SQLite prototype is deliberately excluded by D031.

| Contract | Current version | Where it is carried |
| --- | ---: | --- |
| Crate API | `0.4` | Cargo package version. A 0.x minor release may contain documented beta breaks |
| Store | `1.0` | Manifest and every log-segment header; specified by [STORAGE.md](STORAGE.md) |
| Traqula | `1` | Execution metadata, required HTTP request field, HTTP response, and WASM response |
| Saved constraint | `1` | `CONSTRAINT_VERSION` in Rust, `constraint` in the definition schema |
| Constraint report | `2` | `CONSTRAINT_REPORT_VERSION` in Rust and `version` in the finding report |
| HTTP | `v1` | `/v1/query` and every buffered response |
| SSE | `1` | `version` in every stream event |
| WASM | `1` | `interface_version` in every returned JavaScript object |
| Python | `1` | `positorium.PYTHON_INTERFACE_VERSION` and every `ExecutionResult` |
| Terrain | `1` | Rust report, `/v1/terrain`, and WASM Terrain response |
| Query plan | `2` | Rust `QueryPlan` and the JSON literal returned by `explain search ...;` |
| Logical export | `1` | JSONL header; specified by [TRANSFER.md](TRANSFER.md) |
| Identity remap | `1` | JSON remap artifact; specified by [TRANSFER.md](TRANSFER.md) |

Storage, Traqula, saved constraints, HTTP, SSE, WASM, Python, Terrain, query plans, logical export, and identity remapping
evolve independently. A change to one does not silently change another. Adding
Terrain 1 is additive to HTTP v1 and WASM interface 1 and does not change
Traqula 1 or SSE 1. Terrain rejects an unsupported `terrain_version`
independently. Patch releases remain compatible. A beta minor may make a
documented break; where practical, published syntax and APIs receive one minor
release of warnings and mechanical rewrite guidance. Security, corruption, and
never-published behavior may be corrected immediately with release notes.

HTTP v1 negotiates response compression through `Accept-Encoding`. Responses
vary on that header and use `Content-Encoding` for `zstd` or `gzip`. Decoding
preserves the JSON and SSE 1 formats. An unacceptable encoding returns HTTP
`406` and a malformed quality weight returns HTTP `400`. These negotiation
failures have empty bodies and execute no Traqula commands. See
[HTTP response compression](../guides/OPERATIONS.md#http-response-compression).

Python interface 1 embeds the same Rust database and Traqula 1 engine used by
the native surfaces. One execution returns an ordered collection of result
sets; each projected cell retains its stable kind and exact text. The binding
does not silently coerce literal tokens into Python numeric or temporal values.
Python convenience encoders produce explicit Traqula parameter tokens, and raw
tokens remain available when their exact spelling is identity-bearing.

The optional `family` field refines the existing `literal` result kind.
HTTP, SSE and WASM omit it for other kinds. Clients reading older responses
can fall back to `kind`. Rust and Python expose `None` for cells without a
family. Rust code constructing `ResultCell` with a struct literal must supply
the new field or use `ResultCell::new` or `ResultCell::literal`. Destructuring
patterns can use `..` to ignore the field. [Result examples](TRAQULA.md#results-and-errors)

Crate API `0.4` adds the `family` field above and three fields on
`ServerConfig` for HTTP compression. To keep the default behavior when
constructing a config, use `..ServerConfig::default()` or specify
`compression: true`, `compression_min_bytes: 1024` and `compression_sse: false`.

Crate API `0.3` added `Thing` and `Posit` variants to `ExecutionParameter`.
Rust callers with exhaustive matches must handle both. Each carries a store
UUID and decimal identity in its `text` field. A caller can pass the resulting
reference back to the same store in another script.

The Rust [typed batch API](../guides/RUST.md#insert-typed-batches) adds
`Database::insert_posits` and `insert_posits_with_options`. One call uses
the same canonical identities and atomic publication as one `add posit`
command, including its assertions. Store 1.0, Traqula 1 and the wire formats
are unchanged.

Store `1.0` bootstraps five fixed Role mappings: `posit` (`1`), `ascertains`
(`2`), `thing` (`3`), `class` (`4`), and `subclass` (`5`). The first two support
the assertion contract. The latter three are stable classification vocabulary
only: no store, Traqula, HTTP, WASM, or Terrain contract assigns semantics to a
classification posit's literal value or performs implicit subclass inference.
Such interpretation belongs to an explicit consumer or presentation policy;
ordinary query filtering remains literal and neutral.

Traqula 1 includes atomic `and assert` mutation sugar and `search ... or add
posit ...` identity resolution. The latter may omit `return`; ordinary searches
create result sets only with a return projection. `explain search ...;` always
describes its search in one JSON plan cell through the same result contract,
without evaluating rows or executing the search's fallback. Ordinary
query variables remain lexical. Within the compound operation, same-name Thing
or Posit query/allocation binders are explicitly unified into a script mutation
binding, with zero matches executing the fallback once and one or many matches
promoting the complete identity set.

Query plan 2 adds `incremental` and `materialization_reason`, the `top_k` and
`consume` operators, and early filter placement. An eligible unsorted limit now
reports `presentation_only: false`. Consumers of plan 1 must accept these new
operators and fields before reading plan 2; result-cell, language, and storage
contracts remain unchanged.

Explicit query budgets add optional execution controls without changing
Traqula 1, store 1.0, query plan 2, or result-cell formats. HTTP v1 accepts
`query_limits` and enforces server caps; SSE 1 uses its existing error/end
framing on exhaustion. WASM interface 1 adds `execute_with_query_options`, and
Python interface 1 adds `max_work_units` and `max_memory_bytes` keywords.
Rust `ExecutionOptions` gains `query_limits`; callers using explicit struct
literals must supply it or use `..ExecutionOptions::default()`. Logical work
units and workspace allowances are operational controls, not stable plan cost
estimates or process-memory measurements; see
[Execution budgets](TRAQULA.md#execution-budgets).

Every published store-format break must preserve logical data through a direct
or stepwise offline migration that writes and validates a new store beside the
source. Because store `1.0` is the first published format, there is currently no
older store reader or migrator to ship.
