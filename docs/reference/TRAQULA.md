<img src="./Traqula.svg" alt="Traqula Language Reference" width="200">
<p/>

# Traqula language version 1

Traqula is Positorium's declarative language for recording and querying
transitional propositions. Version 1 is the first published grammar.

## The data model

A posit is a proposition with three parts:

```text
[AppearanceSet, LiteralValue, Time]
```

- A **Thing** is an opaque identity.
- A **Role** is a named identity such as `name`, `wife`, or `` `postal code` ``.
- An **Appearance** is a `(Thing, Role)` pair.
- An **AppearanceSet** is an unordered, duplicate-free set of appearances.
- A **Posit** is an identified proposition consisting of an appearance set, a
  literal value, and a time.

Posits are appended. A later posit does not overwrite an earlier one.

## Commands at a glance

```traqula
add role name, age, `postal code`;

add posit [{(+person, name)}, "Alice", '2024-01-01'],
          [{(person, age)}, 30, '2024-01-01'];

search [{(?person, name), ...}, ?name, ?time]
where ?time <= @NOW
return ?person, ?name, ?time
order by ?time desc
limit 20;
```

Commands end with `;`. Block comments use `/* ... */`.

## Adding roles and posits

Declare roles before using them:

```traqula
add role name, address, `birth date`;
```

Bare roles are Unicode identifiers. Quote a role with backticks when it contains
spaces, punctuation, a reserved word, or a literal `::` sequence.

Mutation variables are scoped to the script being executed:

- `+person` creates and binds a new Thing.
- `person` recalls that binding in a later posit.
- An optional leading `+p` binds the identity assigned to a newly added posit.

```traqula
add role name;
add posit +p [{(+person, name)}, "Alice", @NOW],
          [{(p, posit), (person, ascertains)}, 100%, @NOW];
```

Each `add role` or `add posit` command commits atomically. Earlier successful
commands remain committed if a later command fails.

### Script visibility

A script containing only ordinary `search` and `explain` commands acquires one
published view before executing any commands. Read-only scripts can run concurrently
with each other and with a writer. `explain search ... or add posit ...` also
uses a read view because it only describes the fallback.

Scripts consisting entirely of `add role` and `add posit` commands can prepare
concurrently. Each script expands its own bindings, appearance sets, and
assertions using private identities. At commit, one writer resolves roles and
identities against the current store and applies the commands in script order.
An assertion points to the canonical identity of its target, including when a
proposition occurs several times in the script. A command that references
its own earlier Posit bindings stages them under the writer lock, where it
can resolve an existing proposition to its canonical identity.

A standalone `search ... or add posit ...` starts on a published view. A hit
can finish while a writer is active. On a miss the command acquires the writer
lock and repeats the search if the published view changed. Both evaluations
share the original clock, parameters, deadline, and work budget. The caller
receives metadata and rows for the final branch once.

Scripts that combine queries and mutations retain the writer lock for the
whole script and see their own earlier changes. For every mutating script,
completed commands become visible to new readers when the script exits,
including after an error or cancellation. A streaming mutation script may emit
rows before publication. Readers already running keep their original view.

### Adding and asserting atomically

`and assert` creates the assertion envelope together with its target posit:

```traqula
add posit +claim [
  {(+case, status)}, "open", '2024-03-01'
] and assert +evidence by +registry with 75% at @NOW;
```

This is syntax sugar for an ordinary target posit and an ordinary assertion
posit with the exact `{posit, ascertains}` appearance set. `claim` and
`evidence` bind their canonical posit identities; `registry` binds the source
Thing. Use `by registry` to recall a script binding or `by $dev` to supply a
store-qualified identity parameter. For example, `and assert +a by $dev with
100% at $t` binds the same assertion as an explicit `{(claim, posit),
($dev, ascertains)}` envelope with that certainty and time. Source,
certainty, and assertion time are mandatory and remain independent of the
target's value and appearance time.

The target and every generated assertion envelope are one command and one
durable batch. If the target proposition already exists, its canonical posit
identity is reused. If the source binding contains several Things, one
assertion posit is generated for every target/source combination.

A later addition in the same command can also reference the generated assertion.
For example, this stores the claim, assertion and meta-assertion in one commit.

```traqula
add posit +claim [{(+case, status)}, "open", @NOW]
            and assert +evidence by +registry with 75% at @NOW,
          [{(evidence, posit), (+reviewer, ascertains)}, 90%, @NOW];
```

### Searching or adding

`search ... or add posit ...` resolves durable identities without giving
variable names persistent meaning:

```traqula
search
  [{(?registry, registry_code), ...}, "SE-CIVIL-REGISTRY", *]
or add posit
  [{(+registry, registry_code)}, "SE-CIVIL-REGISTRY", @NOW];

add posit [{(+case, status)}, "open", @NOW]
  and assert by registry with 100% at @NOW;
```

The complete search is evaluated first. With zero matching rows, the add branch
runs once. With one or many rows, it does not run. Identity query binders and
fallback allocation binders having the same name and domain are unified into a
script mutation binding: here `?registry` or `+registry` both establish
`registry` for subsequent additions. Multiple matches remain a set and later
posit construction fans out over that set. Cardinality aggregation and
conditions on aggregates are deliberately deferred.

Start a script with `strict mutations;` to reject a write that consumes a
promoted binding holding several identities. A lookup may still return many
rows. The guard runs when a later addition uses the binding, including inside a
fallback or as an assertion source. Earlier successful commands stay committed.

A second search introduces fresh `?` variables even if a previous command
promoted the same name. To find turn 5 of a particular session, join the key
and turn in one search, or supply the session as a typed parameter.

```traqula
strict mutations;
search [{(?t, turn), ($s, session)}, 5, *]
or add posit [{(+t, turn), ($s, session)}, 5, @NOW];
add posit [{(+i, cited_item), (t, cited_turn)}, "quote", @NOW];
```

A lookup using `{(?e, epoch)}` matches a unary appearance set. To accept
an epoch with additional roles, use `{(?e, epoch), ...}`. Include the
session appearance if the epoch lookup is scoped to one session.

The writer confirms absence against the current store and holds the lock
through the fallback. When the fallback supplies a match for the missing key,
concurrent callers create it once. An `and assert` suffix belongs to the fallback's add
branch and shares its atomic durable batch.

`return` is optional. Omitting it emits no result set; it does not prevent the
compound command from binding identities. When present, every returned
identity must also have an allocation binder in the fallback so either branch
can supply the same result shape. Ordinary searches still keep `?` variables
lexical: only the explicit `search ... or add posit ...` join promotes matching
Thing and Posit binders into mutation scope.

Both branch domains and the complete return shape are validated before the
search reads data or calls a result sink. Invalid compounds therefore emit no
metadata or rows and execute no fallback mutation, whether the current search
would have zero or many matches. `distinct`, `order by`, and `limit` apply to
rows from either branch. A sink that stops at metadata suppresses fallback row
presentation but does not cancel an otherwise valid atomic fallback mutation.

## Search variables and domains

Search variables always start with `?` and are lexical to one `search` command.
They do not carry into a later search. A variable acquires a domain from its
position:

- Thing: `(?person, name)`
- Role: `(?person, ?role)`
- Posit: `?p = [...]`
- AppearanceSet: `?set = {...}`
- LiteralValue: the second posit slot
- Time: the third posit slot or `as of ?cutoff`

Reusing a variable performs an equality join. Reusing it in incompatible
domains is a typed query error.

```traqula
search [{(?person, name), ...}, ?name, *],
       [{(?person, age), ...}, ?age, *]
return ?person, ?name, ?age;
```

`*` matches without binding. `?left|?right` in a Thing slot matches either
already-bound identity.

## Exact and open appearance-set patterns

Appearance-set matching is exact by default:

```traqula
search [{(?wife, wife), (?husband, husband)}, "married", *]
return ?wife, ?husband;
```

That pattern matches an appearance set containing exactly those two members.
Add a trailing `...` to request subset matching:

```traqula
search [{(?person, name), ...}, ?name, *]
return ?person, ?name;
```

Use `*` for any complete appearance set. Bind whole structures explicitly when
needed:

```traqula
search ?p = [?set = {(?thing, ?role), ...}, ?value, ?time]
return ?p, ?set, ?thing, ?role, ?value, ?time;
```

## Literal values and comparisons

Traqula preserves the complete accepted token for every literal:

- integer and decimal: `6`, `+006.00`
- string: `"text"`
- JSON object: `{"key": [true, null]}`
- certainty: `75%`
- time-valued literal: `'2024-05'`

The comparison relations are deliberately different:

```traqula
where ?value === +006.00  /* exact token identity */
where ?value = 6          /* nominal semantic equality */
where ?value ?= 6         /* declared possible-value sets intersect */
```

Integer and decimal comparisons use exact arbitrary-precision arithmetic.
Certainty compares only with certainty and requires `%`. String equality
decodes escapes but does not normalize text; string ordering is not supported.
JSON nominal equality is structural, while `===` preserves presentation such as
key order, spacing, and numeric spelling.

Ordering operators are `<`, `<=`, `>`, and `>=`.

### JSON Pointer

`json_at(document, pointer)` reads one value from a JSON document.
`json_exists(document, pointer)` tests whether that location exists, including
when its value is `null`. Both functions work in searches and saved constraints.

```traqula
search ?record = [{(?order, document)}, ?doc, *]
where json_at(?doc, "/shipping/country") = "SE"
  and json_exists(?doc, "/items/0/quantity")
return ?order, ?record, json_at(?doc, "/items/0/quantity") as ?quantity
order by ?quantity;
```

The document can be a bound appearing value, a JSON literal (object, array,
boolean, or null), or a JSON literal parameter. The pointer can be a
double-quoted string or a string literal parameter such as `$path`.
The empty string selects the whole document.
`/` selects an object member with an empty name. Use `~1` for a slash in a
member name and `~0` for a tilde. Array indexes start at zero and use unsigned
decimal digits without leading zeros. A malformed pointer, such as `"/a~2b"`,
raises a query error even when the search has no rows. [JSON Pointer string syntax](https://www.rfc-editor.org/rfc/rfc6901#section-3)

A missing member, an out-of-range array index, or a non-JSON appearing value
makes `json_exists` false and makes a `json_at` comparison match no row.
`where not json_exists(?doc, "/orderDate")` finds documents missing that field.
`where json_at(?doc, "/orderDate") = null` finds documents that explicitly
contain a null there. A constraint about a field in one document can return
the document's posit as its witness.

Use `json_at` on either side of a comparison. Strings, numbers, booleans,
nulls, arrays, and objects retain their JSON types. For example, `1.00e2`
equals `100` and is distinct from `"100"`. Numeric ordering uses exact
arithmetic. The `===` operator and returned cells preserve the selected
token's spelling, including string escapes and spacing inside a container.

In `return`, `as ?name` gives the column a fresh name that can also be used in
`order by`. Without an alias the function call supplies the column name.
Returning `json_at` requires a value on every selected row. If a field is
optional, guard the projection with `where json_exists(...)` or return
`json_exists` to see presence or absence for each row.

## Saved constraints

A constraint is a named policy Thing. Its read-only Traqula source is the
string value of an ordinary posit.
Run a check when the evidence is ready for the question you want answered.

```traqula
add role order_record, order_date;
add posit [{(+o, order_record)}, "A-17", '2026-11-01'];

add constraint +original "Every order has a date" at '2026-11-01' {
    search ?record = [{(?order, order_record)}, *, *]
    not exists { [{(?order, order_date)}, *, *] }
    return ?order, ?record;
};

check constraint original;
check constraint "Every order has a date" as of '2026-11-15';
```

Adding the same name appends a source revision to the existing policy.
The optional `at` sets its appearance time and otherwise defaults to the
script's single `@NOW`. The complete text inside the braces, including
whitespace and comments, is stored verbatim in a deterministically quoted
string. Retrying the same source at the same time returns the same Posit.
The save result has columns `policy` (Thing), `revision` (Posit) and `store`
(quoted UUID). The optional local binding refers to the revision.

| Command | Selection |
| --- | --- |
| `check constraint "Every order has a date";` | The uniquely latest applicable revision at the script's `@NOW` |
| `check constraint "Every order has a date" as of $cut;` | The unique maximal source whose appearance time is definitely at or before the supplied cut |
| `check constraint $revision;` | That exact source Posit, including a superseded or scheduled revision |
| `add constraint of $policy at $starts { … };` | A new revision of a specific policy Thing, including when several policies share a name |

Distinct revisions with equal or incomparable maximal times produce a diagnostic
with their Posit identities. Two different edits in one script share the same
clock unless given explicit times. A day-precision appearance time represents
the whole day. To start a revision at midnight, use an instant such as
`at '2026-12-01 00:00:00'`. A backdated save can change a subsequent historical
lookup. Pin the revision to reproduce the choice of code. Reproducing the
findings also requires the original inputs, clock and evidence cuts.

The first successful save creates a declared class named `Constraint` if needed.
Discovery uses direct class membership and the shared `name` role. Several
matching policy Things make the name ambiguous. With several declared classes
named `Constraint`, qualify a named command with `in class $class` immediately
after the name. A check of an unknown policy, a policy without a source, and
a policy with only future revisions gives a distinct diagnostic in each case.

### Findings, coverage and audits

The first projected column identifies the subject Thing or Posit. Project
witness Posits and any observed values in the remaining columns. A bare search
returns candidate violations. For several findings in one revision, place
labeled searches inside its source using `violations "expectation" { search …; }`,
`unresolved "reason" { search …; }` or `evidence "reason" { search …; }`.
For a rule with competing interpretations, `permits "reason" { search …; }`
and `forbids "reason" { search …; }` report possible outcomes for the subject
in the first column. Conflicting outcomes for one subject give an unresolved
finding. With complete evidence, a subject with only forbidden outcomes
violates the rule. Permitted outcomes carry their evidence in the report.
All searches share one view, clock, cancellation token and work budget. The
checker supplies `$constraint_revision` and `$constraint_policy` in the saved
searches. Other parameters come from the check invocation.

A check returns one row with `policy`, `revision`, `store` and `report`. The
last cell contains a JSON object. Report version 2 includes the verdict,
per-finding subject, expected condition, observed cells, witnesses, and any
supporting evidence. It also includes the selected policy cutoff, revision time,
definition schema, resolved parameters and clock. `snapshot.count` counts all
Posits in the checked store view. `snapshot.digest` is the same SeaHash of the
sorted, little-endian Posit identities as in version 1. `read_posits` lists the
identities consulted by this check, and `source_digest` fingerprints its source.
To include the complete sorted list in `snapshot.posits`, write
`check constraint "policy" with full manifest;`. Put `with full manifest` after
any `with readiness` clause and before `record by`. An audit describes the view
immediately before its own record was added.

| Evidence | Verdict |
| --- | --- |
| A definite violation, such as a recorded negative quantity | `violated` |
| Absence or history-dependent findings while a delivery is pending, an explicit unresolved finding, or zero findings without declared coverage | `indeterminate` |
| Complete coverage with zero violations and zero unresolved findings | `satisfied` |

To declare a load complete, identify the revision and an immutable delivery
manifest. Each manifest entry points to a delivered Posit using `delivery`. An
additional `previous` appearance links to the preceding entry. A maintainer who
knows the expected load can use a receipt for a completed empty export. The
checker follows the visible links and lists outstanding identities in `missing_inputs`.
This example continues the script above.

```traqula
add role receipt, delivery, manifest, policy;
add posit +batch [{(+loader, receipt)}, "orders and dates loaded", @NOW];
add posit +entry [{(batch, delivery)}, "included", @NOW];
add posit +ready [{(original, policy), (entry, manifest)}, "ready", @NOW];
check constraint original with readiness ready record by loader;
```

The missing date now gives a violation. For a parameterized check, use
`{"ready":{"parameters":{…},"clock":null}}` as the declaration value, copying
the `scope` of the intended check. A body that uses `@NOW` records that clock
in its scope. `record by` explicitly saves the completed report as a posit about
the revision and ascertains it at 100% by the supplied evaluator. The returned
`audit` column identifies it. The frozen report retains its originating store
UUID when transferred. Ordinary checks only read. A row cap, timeout or budget
that prevents an exhaustive evaluation gives an execution error.

The worked cancellation constraint joins country windows, signed decisions
and delegation evidence. Each returned witness identifies a recorded business
act. [Cancellation constraint](../../traqula/cancellation-constraint.traqula)

## Time and snapshots

Accepted time precision includes year, month, day, minute, second, and
subsecond forms. A coarse time denotes a half-open interval, so mixed-precision
times can overlap without being ordered. `@BOT`, `@NOW`, and `@EOT` are built-in
constants. One `@NOW` value is resolved for the complete script.

In a `where` clause, `?=` tests overlap between appearance-time bindings.
A date in the second posit slot is a literal value. Two such literals compare
by their tokens with `?=` in Traqula 1. Named `where` predicates accept
either operand source. Use `overlaps(a,b)`,
`disjoint(a,b)`, `contains(a,b)`, `within(a,b)`, `definitely_before(a,b)`,
`possibly_before(a,b)` and their `after` counterparts. Finite intervals are
half-open. `add_days(a,n)` and `subtract_days(a,n)` shift both endpoints
by checked UTC calendar days. `min_days_between(a,b)` and
`max_days_between(a,b)` give inclusive bounds for the signed day difference
from `a` to `b` and take an integer comparison, such as
`where min_days_between(?placed, ?cancelled) > 30`. A calendar shift can
cross a month boundary. Sentinel arithmetic and overflow are errors.
A correlated `not exists { … where … }` may use these predicates against
outer bindings and locals.
[Temporal operations for constraints](../design/CONSTRAINTS.md#temporal-operations-for-traqula)

`as of` first matches the pattern structurally, then keeps every maximal
matching posit at or before the cutoff for each appearance set. Equal-time and
incomparable maxima are preserved:

```traqula
search [{(?person, name), ...}, ?name, ?time] as of '2024-06'
return ?person, ?name, ?time;
```

Use `latest` when value matching must happen before reduction:

```traqula
search latest [{(?case, status), ...}, "wanted", ?time] as of @NOW
return ?case, ?time;
```

An `as of ?cutoff` variable may be bound by another pattern in the same search;
the planner resolves the dependency regardless of source order.

An external binding of a pattern's Posit, LiteralValue, or Time variable joins
the temporally reduced result. It must not hide a newer state before reduction.
For `latest`, literal restrictions written inside that pattern are applied
before reduction; external field-variable bindings still join its result.

### History, snapshots, and assertions are separate

A search without `as of` reads recorded history. Ordinary `as of` reduces that
history to the maximal posit proposition or propositions for each complete
appearance set. It does not inspect who asserted a posit, combine certainty,
or choose a preferred source.

Ask which layer the query is intended to read:

- `as of t` asks which recorded posit states are latest at one appearance-time
  cut. It reads posit history directly, independently of whether any source
  currently asserts, previously asserted, or retracted those target posits.
- `in effect T, t` asks which source assertions are effective at an
  assertion-time cut `T` about target states at an appearance-time cut `t`. It
  reads assertion-backed evidence, preserves source-local alternatives, and
  applies retractions. Both operators are available in Traqula 1.

The target pattern can look identical because the operators answer different
questions:

```traqula
/* Raw state: which name posits are latest by appearance time? */
search
  [{(?person, name)}, ?name, ?appeared] as of @NOW
return
  ?person, ?name, ?appeared;

/* Effective evidence: which names do sources currently assert? */
search
  [{(?person, name)}, ?name, ?appeared] in effect @NOW, @NOW
return
  ?person, ?name, ?appeared;
```

The first query can return a latest name posit even if nobody asserts it. The
second returns one binding per matching effective assertion, so two sources
asserting the same name produce two rows unless `return distinct` is requested.
The first `in effect` operand is assertion time and the second is target
appearance time; the fixed arity makes the comma syntax unambiguous. A later
zero-certainty assertion by the same source retracts that exact target posit.
Resolution then retains every equal or incomparable maximum at both temporal
stages. Target value and time predicates run after this reduction, so they
cannot resurrect older matching evidence.

When a target role, a bound appearance or a complete appearance set narrows
the search, the engine can follow the matching target identities to their
assertions. It retains the full history of each selected set across sources.
Unbound searches resolve the entire assertion body. Both paths check malformed
assertions and missing targets at the assertion cutoff, even outside the
requested sets. The assertion candidate estimate in `explain` remains a
store-wide upper bound because a single target may have many assertions.

Use `via` when provenance must be visible or correlated with another pattern:

```traqula
search ?claim = [{(?person, name)}, ?name, ?appeared]
  in effect @NOW, @NOW
  via ?assertion = [
    {(?claim, posit), (?source, ascertains)},
    ?certainty,
    ?asserted
  ]
return ?person, ?name, ?source, ?certainty, ?asserted;
```

Without `via`, provenance remains hidden but its source-local bag multiplicity
is preserved. `via` must describe the exact `{posit, ascertains}` assertion
shape. `latest` cannot be combined with `in effect`.

Assertions are ordinary posits joined explicitly through the reserved `posit`
and `ascertains` roles:

```traqula
search ?claim = [{(?case, status), ...}, ?status, ?changed],
       [{(?claim, posit), (?source, ascertains)}, ?certainty, ?asserted]
return ?case, ?status, ?changed, ?source, ?certainty, ?asserted;
```

Five Roles have fixed identities in the accepted version 1 model: `posit`,
`ascertains`, `thing`, `class`, and `subclass`. Only `posit` and `ascertains`
participate in built-in assertion resolution. Information-in-effect selection is
implemented as the neutral `in effect` query operation. Source preference,
certainty combination, and accepted-truth selection remain separate application
policies. None alters
ordinary snapshot semantics or silently discards disagreement.

The three classification Roles are stable vocabulary, not an inference engine.
Traqula treats their values as ordinary literals and does not give `"active"`,
`"inactive"`, or any other value hidden meaning. Direct classification evidence
can be explored with an ordinary pattern:

```traqula
search ?classification = [
  {(?member, thing), (?class, class)},
  ?state,
  ?appeared
]
return ?classification, ?member, ?class, ?state, ?appeared;
```

A consumer may select a class and decide which states, positors, certainties,
and temporal cuts to display. Subclass closure is likewise an explicit consumer
policy over `{(?child, subclass), (?parent, class)}` posits; ordinary search does
not traverse it implicitly.

## Query algebra

Multiple patterns in one branch form a natural join and preserve bag
multiplicity. `union` appends another branch. Returned variables and variables
used by an outer `where`, `order by`, or correlated `not exists` must be bound
in every union branch, with the same domain in each branch. Other positive
bindings remain private to their branches and are not promoted into mutation
scope after the search.

`not exists` is a safe correlated anti-join. Variables already bound positively
are correlated; variables introduced inside the block are local existential
variables and cannot escape it. Separate blocks have separate local scopes.
Absence of recorded evidence does not assert that a proposition is false.

```traqula
search [{(?person, name), ...}, ?name, *]
union [{(?person, alias), ...}, ?name, *]
not exists { [{(?person, retired), ...}, "yes", *] }
return distinct ?person, ?name
order by ?person
limit 100;
```

The result pipeline is projection, optional `distinct`, deterministic
`order by`, then `limit`. Without `distinct`, duplicate rows are meaningful and
are retained. `asc` is the default direction; `desc` reverses it.
Limits must be non-negative integers within the supported count range; negative
or overflowing counts are errors. Ordering literal values requires compatible
numeric families (integer/decimal) or certainty values; certainty cannot be
mixed with ordinary numbers. String ordering is unsupported.

## Execution plans

Prefix a search with `explain` to inspect the chosen plan:

```traqula
explain search [{(?person, name)}, ?name, ?time] as of '2025'
return ?person, ?name
order by ?person
limit 20;
```

`explain` produces one result set with one `plan` column and one JSON literal
cell. It uses the usual Rust, HTTP, SSE, WASM, and Python result framing. It
does not scan result rows, resolve effective evidence, allocate identities, or
execute an `or add` fallback. It validates the search and fallback binding
shape before returning a plan. Other commands in the same script still execute
normally; `explain` applies only to its attached search.

The JSON has an independent `version` (`2`), `resolved_now`, and an operator
tree under `root`. Each node describes its operation, typed `bindings`, and
`inputs`. Plans show chosen pattern order, scopes and dependencies, full scans
or bitmap access, candidate estimates, temporal reduction and field-filter
placement, effective-evidence cuts, projection, ordering, and limits. Candidate
estimates come from catalog/index sizes and are upper bounds, not measured
cardinalities after matching. The planner considers literal-value postings,
bound identities and role postings. For `($s, session)`, it counts posits for
that identity in appearance sets compatible with the pattern's roles. For
example, an exact `{(?i, item), ($s, session)}` lookup excludes the session's
epochs from its estimate. The planner prefers patterns connected to known
identities or earlier bindings.

An identity equality can also anchor a conjunction, such as
`where ?s = $s and ?introduced < ?at and ?c > 0%`. A preceding certainty
comparison also permits the anchor when the stored value families show that
the comparison is valid for every candidate. If an earlier comparison or
absence check could raise a data error, the planner preserves its evaluation
order. Historical patterns still select the state at their cutoff before
testing its value. A changed database may produce a different plan.

The plan's `incremental` flag reports whether scans, nested-loop joins, union,
filters, absence checks, and projection pass rows directly to their consumers.
For these plans, predicates run as soon as their operands are bound, after any
temporal reduction in the producing pattern. An absence block stops at its
first complete match. `distinct` retains the first occurrence of each projected
row. The unbounded result has the same row order and bag multiplicity as full
materialization.

An eligible unsorted `limit` reports `presentation_only: false`: execution stops
after finding one additional projected, distinct-if-requested row, so `limited`
is true only if an omitted row actually exists. A stopped row sink also stops
upstream work. An ordered limit still consumes every input row, validates all
sort keys, and uses `top_k` to retain at most `limit + 1` rows. Numeric sort keys
are interpreted once per row using exact decimal arithmetic. Equal sort keys
preserve input order. An unlimited sort retains the full result. A limit of
the largest supported integer uses the full sort to avoid lookahead overflow.

`materialization_reason` is null for incremental plans. Otherwise it identifies
the full-evaluation requirement: `literal_comparisons_require_complete_validation`,
`effective_evidence_requires_complete_validation`, or
`search_or_add_requires_complete_identity_bindings`. Nominal literal pattern
matches and non-exact literal predicates can fail on later values; effective
evidence can also fail during resolution. Such searches retain the original
evaluation barriers, even with a small limit or stopped sink. `search ... or add`
always validates and collects all matching identities before presentation or
fallback mutation. Static query errors and sort comparison errors still occur
before metadata or rows are emitted.

Direct role, value and appearance-set scans iterate the posting in the pinned
read view. Combining several sets for a bound Thing can still require a
temporary bitmap. Temporal patterns reduce complete candidate histories,
full scans sort candidate identities, and `distinct` retains its seen
rows. Cancellation or operational errors may terminate a stream after earlier
rows were delivered. The explained query's limit does not truncate its
explanation. `EXPLAIN ANALYZE` is not implemented.

Rust callers can use `Engine::explain` or `Engine::explain_with_options` to get a
typed `QueryPlan` directly. These methods accept exactly one search (optionally
prefixed by `explain`) and reject scripts containing other commands before any
mutation. Typed parameters and a supplied clock resolve once per invocation,
as for normal execution. The returned plan describes that invocation; it is
not a reusable prepared-query handle.

`explain` is contextual and does not reserve an existing mutation-variable name.

## Execution budgets

`ExecutionOptions::query_limits` accepts `QueryLimits { max_work_units,
max_memory_bytes }`. Both fields are optional unsigned 64-bit integers. Rust,
Python, and WASM default to unlimited query budgets; zero is a valid cap. HTTP
applies server caps even when the request omits these fields.

```rust
use positorium::{ExecutionOptions, QueryLimits};

let options = ExecutionOptions {
    query_limits: QueryLimits {
        max_work_units: Some(1_000_000),
        max_memory_bytes: Some(64 * 1024 * 1024),
    },
    ..ExecutionOptions::default()
};
// Pass options to Engine::execute_collect_with_options or a streaming method.
```

Work units accumulate across all searches in one script. They charge candidate
visits, structural matching attempts, join and filter steps, temporal reduction,
projection, and batched index/sort work. Bitmap operations are charged from
their input cardinalities before running; comparison sorts prepay
`rows * ceil(log2(rows)) * key_count`. These are logical units, not elapsed time
or exact CPU comparisons. Counts depend on the plan and implementation and may
change between releases. Use a deadline as well when wall-clock time matters.

The memory cap bounds **simultaneously reserved query workspace**. Accounting
includes owned bindings and literal tokens, index iterators, temporary bitmaps,
full-scan identities, materialized relations, distinct seen-state, ordering buffers,
temporal scratch, fallback identity sets, and cached effective evidence for
each pair of cuts and target restriction. Operators release reservations as
they finish so the next search can reuse the memory. The engine charges vector
capacity and owned payload explicitly. Trees, hash sets, bitmaps, and temporal
scratch use conservative per-entry allowances. These reservations do not
measure or cap process RSS or individual allocator requests.

Shared database objects, parsing/planning, mutation staging, and caller-owned
output buffers are outside these query budgets. Built-in collecting APIs also
retain their output outside the workspace cap. Combine budgets with result row
limits or streaming when output could be large. `EXPLAIN` does not execute its
query and does not consume query work or workspace budgets.

Exhaustion returns `DatabaseError::ResourceLimit`, identifying `query work units`
or `query memory bytes` and the configured cap. It aborts the script: a failed
search never triggers `or add` or subsequent mutations. Earlier successful
mutation commands remain committed. A stream may already have emitted metadata
or rows before a budget fails; those rows are a partial result, not successful
completion. A new execution starts with fresh budgets.

HTTP requests use a `query_limits` object with `max_work_units` and
`max_memory_bytes`; clients may only lower the configured server caps. See
[operational limits](../guides/OPERATIONS.md#trusted-interface-and-resource-limits).
WASM callers use `engine.execute_with_query_options(script, { query_limits:
{ max_work_units: 1000000, max_memory_bytes: 67108864 } })`; the same options
object also accepts `parameters` and `max_rows_per_search`. Existing WASM
execution methods retain their defaults. Python exposes `max_work_units` and
`max_memory_bytes` as execution keywords; see
[execution controls](../guides/PYTHON.md#execution-controls).

## Typed parameters

`$name` denotes a value supplied separately by the Rust, HTTP, or WASM API.
Parameters carry literal tokens, times, or store-qualified Thing and Posit
references. Identity parameters use `{"kind":"posit","text":"<store UUID>/<decimal identity>"}`
or the corresponding `thing` kind. They can select a constraint revision,
policy, class, readiness declaration or evaluator and take part in identity
comparisons. Both kinds can occupy the Thing slot of a search or mutation,
for example `search ?p = [{($s, session), ...}, *, *] return ?p;` or
`add posit [{($s, session), (+i, item)}, "registered", @NOW];`.
The store UUID is checked on entry. A write also checks that the referenced
Thing or Posit exists. Python's `row.reference("revision")` constructs one from a save
result. Parameter values are supplied independently of the source text.

```traqula
search [{(?item, amount), ...}, ?amount, *] as of $cutoff
where ?amount = $target
return ?item, ?amount;
```

HTTP request:

```json
{
  "traqula_version": 1,
  "script": "search [{(?item, amount), ...}, ?amount, *] as of $cutoff where ?amount = $target return ?item, ?amount;",
  "parameters": {
    "cutoff": {"kind": "time", "text": "2024-12-31"},
    "target": {"kind": "literal", "text": "6.00"}
  },
  "stream": false
}
```

Missing parameters, invalid parameter tokens, and use in the wrong domain are
typed errors.

## Results and errors

Rust, Python, HTTP, SSE and WASM share the structured result format.
Each result cell carries its exact `text` and a `kind` of `thing`, `role`, `posit`,
`appearance_set`, `literal`, or `time`. Literal cells also carry `family`
with one of `string`, `integer`, `decimal`, `certainty`, `json`, or `time`.
The family belongs to the individual cell, so a column can contain several
families. For example, a time in the value slot and a posit's appearance time
have distinct representations.

```json
[
  {"kind": "literal", "text": "95%", "family": "certainty"},
  {"kind": "literal", "text": "'2024-05'", "family": "time"},
  {"kind": "time", "text": "2024-05"}
]
```

Query Studio and the website playground show the observed types under each
column name. Only mixed columns show a badge beside each value. The label
`time literal` identifies the value slot and `time` identifies the time slot.

Parse errors, unknown variables, inconsistent variable domains, unsafe
negation, invalid recall, unsupported comparisons, bad parameters, timeouts,
and cancellation are reported as errors. They do not panic and do not silently
reinterpret source.

For complete API and compatibility boundaries, see [CONTRACTS.md](CONTRACTS.md).
For startup, backup, validation, and recovery procedures, see
[OPERATIONS.md](../guides/OPERATIONS.md). Worked modeling and transfer recipes are in
[COOKBOOK.md](../guides/COOKBOOK.md).
