# Embed Positorium in a Rust application

Add Positorium to an existing Cargo project using stable Rust.

```sh
cargo add positorium@=0.4.0-beta.11 --no-default-features --features persistence
```

For an in-memory application, omit `--features persistence`. To develop against
a local checkout, replace `positorium@=0.4.0-beta.11` with
`--path ../positorium`. The default features also build the CLI and HTTP service.

## Open a database and execute a script

```rust
use positorium::{Database, ExecutionOptions, Result, ResultCellKind};

fn main() -> Result<()> {
    let db = Database::open("orders.store")?;
    db.execute("add role order_number, amount;")?;
    let orders = db.execute_one_with_options(
        "add posit [{(+order, order_number)}, $number, @NOW], \
                   [{(order, amount)}, $amount, @NOW]; \
         search [{(?order, order_number)}, $number, *], \
                [{(?order, amount)}, ?amount, *] return ?order, ?amount;",
        ExecutionOptions::default().bind("number", "A-17").bind("amount", 42_i64),
    )?;
    if let Some(amount) = orders.cell(0, "amount") {
        assert_eq!(amount.kind, ResultCellKind::Literal);
        println!("Recorded amount {}", amount.as_str());
    }
    Ok(())
}
```

`Database::open` accepts a filesystem path and creates the store directory on
first use. Drop the last database handle to release the store lock. Open the
same directory again to recover committed commands. Use `Database::memory()?`
for a database that lives for the lifetime of its handle.

## Insert typed batches

Use `Database::insert_posits` when your application already knows the Thing
identities. It bypasses Traqula parsing and submits one atomic command.
Resolve or create missing identities first. For example,
given an existing sensor, source and role named `reading`, the entire write
can use Rust values.

```rust
use positorium::{BatchTime, Database, InsertError, InsertOptions, InsertResult,
                 PositInput, ThingRef, datatype::Time};

fn write_readings(
    db: &Database,
    sensor: ThingRef,
    source: ThingRef,
    readings: &[(i64, Time)],
) -> Result<InsertResult, InsertError> {
    let set = [(sensor, db.role_ref("reading")?)];
    let rows = readings.iter().map(|(value, time)| {
        PositInput::new(&set, *value, time.clone())
            .and_assert(source, 100, BatchTime::Now)
    }).collect::<Vec<_>>();
    db.insert_posits_with_options(&rows, InsertOptions {
        return_identities: true,
        ..Default::default()
    })
}
```

Use `db.thing_ref(id)` to qualify a numeric ID obtained from that database.
Keep the resulting `ThingRef` with its store UUID when passing it between
components. Each appearance set must be nonempty and use each role at most
once. Many rows can borrow the same set. Pass an `i64` or an exact
`LiteralValue` such as `LiteralValue::new("+0010.00", LiteralFamily::Decimal)`
after checking the constructor's result.

Omit `.and_assert(...)` for a bare target. To record several sources,
repeat the target with different assertions. Certainty is an integer from
−100 to 100. Zero records a source-local retraction. All uses of
`BatchTime::Now` share one instant, returned as `resolved_now`. Set
`InsertOptions::now` to supply a reproducible clock.

`db.insert_posits(&rows)` returns the submitted `targets` and `assertions`
counts and the number of new physical posits in `inserted`. Existing and
repeated posits contribute zero new records. With `return_identities`,
`identities` contains one canonical target and optional assertion identity
per input row, in input order. These references survive reopening the store.

One call accepts at most `MAX_INSERT_ROWS` (16,384) targets. An empty slice
does nothing. Split larger loads with `rows.chunks(MAX_INSERT_ROWS)` when
independent commits are appropriate. `InsertError::Row { index, source }`
identifies an invalid row by its zero-based index, including a foreign
reference. No row from that call is published. `InsertError::Database`
covers batch limits, cancellation, timeouts and storage failures. The usual
durable commit and recovery guarantees apply to each call.

## Parameters and results

- Bind Rust strings and `i64` values to `$name` placeholders with
  `ExecutionOptions::bind`. A string containing quotes or Traqula syntax is
  encoded as a single string value. For an exact literal such as `+0010.00`,
  pass `ExecutionParameter::Literal { text: "+0010.00".into() }`.
  `ExecutionParameter::Time` accepts a time token such as `'2026-11'`.
- `db.execute` returns one result set per projection, in script order. A
  write-only script yields an empty vector. Use `db.execute_one` for exactly
  one result set, including an empty search result. It checks the number of
  projections before applying writes. Both methods accept execution options
  through their `_with_options` counterparts.
- A result set has column names and rows of `ResultCell`. Each cell preserves
  its kind and exact entered text, including quotes, signs and decimal scale.
  The `family` field gives the type of each literal,
  such as `Some(LiteralFamily::Integer)` for the amount above. Other kinds
  have `None`.
  `cell(row, name)` returns `None` for a missing row or column.
- Operations return `positorium::Result<T>`. Use `?` to propagate errors or
  match `DatabaseError` to distinguish parse errors, timeouts, resource limits
  and storage errors. Each successful mutation command commits independently.

To reuse a saved constraint across scripts, call `saved.reference(0, "revision")?`
on the result of `add constraint`. Pass that parameter to
`db.execute_one_with_options("check constraint $rev;", ExecutionOptions::default().bind("rev", revision))?`.
The reference carries the originating store UUID and identifies that exact
revision after a newer definition is saved.

For concurrent callers, share an `Arc<Database>` across threads. Read-only
scripts use one snapshot. For larger results, borrow the same database with
`Engine::new(&db)` and stream rows through `execute_stream_multi_with_options`.
The engine also exposes query plans through `explain`. [Rust API](https://docs.rs/positorium/0.4.0-beta.11/positorium/) · [Traqula reference](../reference/TRAQULA.md)

Run the standalone example from the Positorium checkout with

```sh
cargo run --no-default-features --example embedded
```
