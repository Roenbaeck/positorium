//! Compare construction and submission of asserted, pre-resolved measurements.
//! Each iteration owns a fresh database. Identity lookup, any prefill and
//! dropping the database all happen outside the measured interval.

use super::TemporaryStore;
use criterion::{BatchSize, BenchmarkId, Criterion, Throughput};
use positorium::datatype::Time;
use positorium::{
    BatchTime, Database, ExecutionOptions, ExecutionParameter, InsertOptions, PositInput, RoleRef,
    ThingRef,
};
use std::fmt::Write;

struct Fixture {
    db: Database,
    _store: Option<TemporaryStore>,
    sets: Vec<[(ThingRef, RoleRef); 2]>,
    source: ThingRef,
    times: Vec<Time>,
    options: ExecutionOptions,
}

impl Fixture {
    fn new(disk: bool, populated: bool, size: usize) -> Self {
        let store = disk.then(|| TemporaryStore::new("bulk"));
        let db = match &store {
            Some(store) => Database::new(store.mode()),
            None => Database::memory(),
        }
        .unwrap();
        let keys = (0..52)
            .map(|i| format!("[{{(+a{i}, item_key)}}, {i}, @BOT]"))
            .collect::<Vec<_>>()
            .join(", ");
        db.execute(&format!(
            "add role item_key, metric, segment; add posit {keys};"
        ))
        .unwrap();
        let ids = db
            .execute_one("search [{(?id, item_key)}, ?n, *] return ?id, ?n order by ?n;")
            .unwrap()
            .rows
            .into_iter()
            .map(|r| db.thing_ref(r[0].as_str().parse().unwrap()))
            .collect::<Vec<_>>();
        let metric = db.role_ref("metric").unwrap();
        let segment = db.role_ref("segment").unwrap();
        let sets = ids[..50]
            .iter()
            .map(|&m| [(m, metric), (ids[50], segment)])
            .collect();
        let mut options = ExecutionOptions {
            now: Some(Time::new_datetime_from("2026-12-16T12:34:56.123456789").unwrap()),
            ..Default::default()
        };
        for (i, &id) in ids.iter().enumerate() {
            options = options.bind(format!("k{i}"), id);
        }
        let times = (0..1000)
            .map(|i| {
                Time::new_year_month_from(&format!("{}-{:02}", 2027 + i / 12, 1 + i % 12)).unwrap()
            })
            .collect::<Vec<_>>();
        for (i, time) in times.iter().enumerate() {
            options = options.bind(
                format!("t{i}"),
                ExecutionParameter::Time {
                    text: format!("'{time}'"),
                },
            );
        }
        let fixture = Self {
            db,
            _store: store,
            sets,
            source: ids[51],
            times,
            options,
        };
        if populated {
            for first in (0..size).step_by(16_000) {
                fixture.typed(first, (first + 16_000).min(size), -(size as i64));
            }
        }
        fixture
    }

    fn typed(&self, first: usize, end: usize, offset: i64) {
        let rows = (first..end)
            .map(|i| {
                PositInput::new(
                    &self.sets[i / 1000],
                    i as i64 + offset,
                    self.times[i % 1000].clone(),
                )
                .and_assert(self.source, 100, BatchTime::Now)
            })
            .collect::<Vec<_>>();
        let result = self
            .db
            .insert_posits_with_options(
                &rows,
                InsertOptions {
                    now: self.options.now.clone(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(result.inserted, rows.len() * 2);
    }

    fn text(&self, first: usize, end: usize) {
        let mut cmd = String::from("add posit ");
        for i in first..end {
            if i > first {
                cmd.push_str(", ");
            }
            write!(cmd, "[{{($k{}, metric), ($k50, segment)}}, {i}, $t{}] and assert by $k51 with 100% at @NOW",
                i/1000,i%1000).unwrap();
        }
        cmd.push(';');
        self.db
            .execute_with_options(&cmd, self.options.clone())
            .unwrap();
    }
}

pub fn benchmarks(c: &mut Criterion) {
    // All-target debug tests exercise the same paths on a smaller fixture.
    let rows = if cfg!(debug_assertions) { 100 } else { 50_000 };
    let mut group = c.benchmark_group("append/resolved");
    group.sample_size(10);
    group.throughput(Throughput::Elements(rows as u64));
    for size in [2_000, 16_000] {
        for (store, disk) in [("memory", false), ("disk", true)] {
            for (state, populated) in [("fresh", false), ("populated", true)] {
                for mode in ["text", "typed"] {
                    group.bench_function(
                        BenchmarkId::new(format!("{store}/{state}/{mode}"), size),
                        |b| {
                            b.iter_batched_ref(
                                || Fixture::new(disk, populated, rows),
                                |fixture| {
                                    for first in (0..rows).step_by(size) {
                                        let end = (first + size).min(rows);
                                        if mode == "typed" {
                                            fixture.typed(first, end, 0);
                                        } else {
                                            fixture.text(first, end);
                                        }
                                    }
                                },
                                BatchSize::PerIteration,
                            );
                        },
                    );
                }
            }
        }
    }
    group.finish();

    // Keep the number of posits fixed and vary how many share one indexed
    // value. This exercises singletons, short lists and bitmap promotion.
    let mut group = c.benchmark_group("append/value_posting_length");
    group.sample_size(10);
    group.throughput(Throughput::Elements(rows as u64));
    for copies in [1, 2, 4, 20, 100] {
        let distinct = rows / copies;
        group.bench_function(BenchmarkId::from_parameter(copies), |b| {
            b.iter_batched_ref(
                || Fixture::new(false, false, rows),
                |fixture| {
                    for first in (0..rows).step_by(16_000) {
                        let input = (first..(first + 16_000).min(rows))
                            .map(|i| {
                                PositInput::new(
                                    &fixture.sets[i / 1000],
                                    (i % distinct) as i64,
                                    fixture.times[i % 1000].clone(),
                                )
                            })
                            .collect::<Vec<_>>();
                        let result = fixture.db.insert_posits(&input).unwrap();
                        assert_eq!(result.inserted, input.len());
                    }
                },
                BatchSize::PerIteration,
            );
        });
    }
    group.finish();
}
