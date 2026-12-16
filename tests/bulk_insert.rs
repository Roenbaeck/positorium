use positorium::datatype::Time;
use positorium::{
    BatchTime::Now, CancellationToken, Database, DatabaseError, EffectCut, ExecutionOptions,
    InsertError, InsertOptions, LiteralFamily, LiteralValue, MAX_INSERT_ROWS, PositInput, ThingRef,
};
use std::time::Duration;

const READ: &str = "search ?p = [{(?x, metric), (?s, segment)}, ?v, ?t] return ?p, ?x, ?s, ?v, ?t;";
const EVIDENCE: &str = "search ?p = [{(*, metric), (*, segment)}, ?v, ?t], \
    ?a = [{(?p, posit), (?source, ascertains)}, ?c, ?at] return ?p, ?v, ?t, ?a, ?source, ?c, ?at;";

fn seed(db: &Database) -> [ThingRef; 4] {
    db.execute(
        "add role item_key, metric, segment; \
        add posit [{(+m, item_key)}, 1, @BOT], [{(+s, item_key)}, 2, @BOT], \
                  [{(+a, item_key)}, 3, @BOT], [{(+b, item_key)}, 4, @BOT];",
    )
    .unwrap();
    let ids = db
        .execute_one("search [{(?id, item_key)}, ?n, *] return ?id, ?n order by ?n;")
        .unwrap();
    std::array::from_fn(|i| db.thing_ref(ids.rows[i][0].as_str().parse().unwrap()))
}

fn fixed() -> Time {
    Time::new_datetime_from("2027-03-02T10:01:02.123456789").unwrap()
}

fn with_ids() -> InsertOptions {
    InsertOptions {
        now: Some(fixed()),
        return_identities: true,
        ..Default::default()
    }
}

#[test]
fn same_identities_and_provenance_as_one_add_posit_command() {
    let db = Database::memory().unwrap();
    let [m, s, a, b] = seed(&db);
    let metric = db.role_ref("metric").unwrap();
    let segment = db.role_ref("segment").unwrap();
    let set = [(m, metric), (s, segment)];
    let reverse = [set[1], set[0]];
    let value = LiteralValue::new("+0010.00", LiteralFamily::Decimal).unwrap();
    let month = Time::new_year_month_from("2027-02").unwrap();
    let base = PositInput::new(&set, value.clone(), month.clone());
    let rows = [
        base.clone().and_assert(a, 80, Now),
        PositInput::new(&set, 10, month.clone()),
        PositInput::new(&reverse, value, month.clone()).and_assert(b, -35, Now),
        base.clone().and_assert(a, 80, Now),
        base.and_assert(a, 0, Time::new_date_from("2027-04-01").unwrap()),
        PositInput::new(
            &set,
            LiteralValue::new("10.0", LiteralFamily::Decimal).unwrap(),
            month,
        ),
    ];
    let result = db.insert_posits_with_options(&rows, with_ids()).unwrap();
    assert_eq!(
        (result.targets, result.assertions, result.inserted),
        (6, 4, 6)
    );
    let ids = result.identities.unwrap();
    assert_eq!(ids.len(), rows.len());
    assert_eq!(ids[0], ids[3]);
    assert_eq!(ids[0].target, ids[2].target);
    assert_eq!(ids[0].target, ids[4].target);
    assert_ne!(ids[0].assertion, ids[2].assertion);
    assert_ne!(ids[0].assertion, ids[4].assertion);
    assert_ne!(ids[1].target, ids[5].target);
    assert_eq!(ids[1].assertion, None);
    assert_eq!(ids[5].assertion, None);
    let repeat = db.insert_posits_with_options(&rows, with_ids()).unwrap();
    assert_eq!(repeat.inserted, 0);
    assert_eq!(repeat.identities.unwrap(), ids);

    let script = "add posit [ {($m, metric), ($s, segment)}, +0010.00, '2027-02'] and assert by $a with 80% at @NOW, \
        [{($m, metric), ($s, segment)}, 10, '2027-02'], \
        [{($s, segment), ($m, metric)}, +0010.00, '2027-02'] and assert by $b with -35% at @NOW, \
        [{($m, metric), ($s, segment)}, +0010.00, '2027-02'] and assert by $a with 80% at @NOW, \
        [{($m, metric), ($s, segment)}, +0010.00, '2027-02'] and assert by $a with 0% at '2027-04-01', \
        [{($m, metric), ($s, segment)}, 10.0, '2027-02'];";
    let other = Database::memory().unwrap();
    let [m2, s2, a2, b2] = seed(&other);
    let options = |m: ThingRef, s: ThingRef, a: ThingRef, b: ThingRef| {
        ExecutionOptions {
            now: Some(fixed()),
            ..Default::default()
        }
        .bind("m", m)
        .bind("s", s)
        .bind("a", a)
        .bind("b", b)
    };
    other
        .execute_with_options(script, options(m2, s2, a2, b2))
        .unwrap();
    for query in [READ, EVIDENCE] {
        let typed = db.execute_one(query).unwrap();
        assert_eq!(typed.row_count, 3);
        assert_eq!(typed.rows, other.execute_one(query).unwrap().rows);
        assert!(
            typed
                .rows
                .iter()
                .all(|row| row.iter().any(|cell| cell.as_str().contains("2027-02")))
        );
    }
    // A textual replay on the same store must reuse the typed targets and envelopes.
    db.execute_with_options(script, options(m, s, a, b))
        .unwrap();
    assert_eq!(db.execute_one(EVIDENCE).unwrap().row_count, 3);
    let after = Time::new_date_from("2027-05-01").unwrap();
    let effective = db
        .information_in_effect(EffectCut::new(after.clone(), after))
        .unwrap();
    assert_eq!(effective.assertions().len(), 1);
    let assertion = &effective.assertions()[0];
    assert_eq!(assertion.positor(), b.id());
    assert_eq!(assertion.target_identity(), ids[2].target.id());
    assert_eq!(
        assertion.assertion_identity(),
        ids[2].assertion.unwrap().id()
    );
    assert_eq!(assertion.certainty_percent(), -35);
    assert_eq!(assertion.assertion_time(), &fixed());
}

#[test]
fn invalid_middle_row_never_publishes_any_prefix() {
    let db = Database::memory().unwrap();
    let [m, s, a, _] = seed(&db);
    let foreign = Database::memory().unwrap();
    let [foreign_m, _, foreign_a, _] = seed(&foreign);
    let metric = db.role_ref("metric").unwrap();
    let segment = db.role_ref("segment").unwrap();
    let set = [(m, metric), (s, segment)];
    let foreign_thing = [(foreign_m, metric)];
    let foreign_role = [(m, foreign.role_ref("metric").unwrap())];
    let unknown = [(db.thing_ref(u64::MAX), metric)];
    let duplicate = [(m, metric), (s, metric)];
    let good = PositInput::new(&set, 1, Now).and_assert(a, 90, Now);
    for bad in [
        PositInput::new(&[], 2, Now),
        PositInput::new(&foreign_thing, 2, Now),
        PositInput::new(&foreign_role, 2, Now),
        PositInput::new(&unknown, 2, Now),
        PositInput::new(&duplicate, 2, Now),
        PositInput::new(&set, 2, Now).and_assert(foreign_a, 90, Now),
        PositInput::new(&set, 2, Now).and_assert(db.thing_ref(0), 90, Now),
        PositInput::new(&set, 2, Now).and_assert(a, 101, Now),
        PositInput::new(
            &set,
            LiteralValue::new("1", LiteralFamily::Json).unwrap(),
            Now,
        ),
        PositInput::new(
            &set,
            LiteralValue::new("'bad'", LiteralFamily::Time).unwrap(),
            Now,
        ),
    ] {
        let err = db
            .insert_posits(&[good.clone(), bad, PositInput::new(&set, 3, Now)])
            .unwrap_err();
        assert!(matches!(err, InsertError::Row { index: 1, .. }), "{err}");
        assert_eq!(
            db.execute_one("search [*,?v,*] return ?v;")
                .unwrap()
                .row_count,
            4
        );
    }
    assert!(matches!(
        db.role_ref("missing"),
        Err(DatabaseError::UnknownRole(_))
    ));
    assert_eq!(db.insert_posits(&[good]).unwrap().inserted, 2);
}

#[test]
fn shared_clock_bounds_and_cancellation() {
    let db = Database::memory().unwrap();
    let [m, s, a, _] = seed(&db);
    let set = [
        (m, db.role_ref("metric").unwrap()),
        (s, db.role_ref("segment").unwrap()),
    ];
    let row = PositInput::new(
        &set,
        LiteralValue::new("@NOW", LiteralFamily::Time).unwrap(),
        Now,
    )
    .and_assert(a, 100, Now);
    assert_eq!(db.insert_posits(&[]).unwrap().inserted, 0);
    let too_many = vec![row.clone(); MAX_INSERT_ROWS + 1];
    assert!(matches!(
        db.insert_posits(&too_many),
        Err(InsertError::Database(DatabaseError::ResourceLimit { .. }))
    ));
    let token = CancellationToken::new();
    token.cancel();
    let options = InsertOptions {
        cancellation: Some(token),
        ..Default::default()
    };
    assert!(matches!(
        db.insert_posits_with_options(&too_many[..1], options),
        Err(InsertError::Database(DatabaseError::Cancelled))
    ));
    let options = InsertOptions {
        timeout: Some(Duration::ZERO),
        ..Default::default()
    };
    assert!(matches!(
        db.insert_posits_with_options(&too_many[..1], options),
        Err(InsertError::Database(DatabaseError::Timeout))
    ));
    assert_eq!(db.execute_one(READ).unwrap().row_count, 0);
    let result = db.insert_posits(&[row.clone(), row]).unwrap();
    assert!(result.identities.is_none());
    assert_eq!(result.inserted, 2);
    let evidence = db.execute_one(EVIDENCE).unwrap();
    let expected = result.resolved_now.to_string();
    for column in ["v", "t", "at"] {
        assert_eq!(
            evidence
                .cell(0, column)
                .unwrap()
                .as_str()
                .trim_matches('\''),
            expected
        );
    }
}

#[cfg(feature = "persistence")]
#[test]
fn one_durable_batch_reopens_with_canonical_ids_and_no_rejected_rows() {
    use positorium::maintenance::inspect_store;
    let path = std::env::temp_dir().join(format!(
        "positorium-typed-{}-{}",
        std::process::id(),
        Database::memory().unwrap().store_id()
    ));
    let db = Database::open(&path).unwrap();
    let [m, s, a, b] = seed(&db);
    let set = [
        (m, db.role_ref("metric").unwrap()),
        (s, db.role_ref("segment").unwrap()),
    ];
    let row = PositInput::new(
        &set,
        LiteralValue::new("-07.500", LiteralFamily::Decimal).unwrap(),
        Time::new_year_month_from("2026-07").unwrap(),
    );
    let rows = [
        row.clone().and_assert(a, -100, Now),
        row.clone().and_assert(b, 75, Now),
    ];
    let result = db.insert_posits_with_options(&rows, with_ids()).unwrap();
    let before = db.execute_one(EVIDENCE).unwrap().rows;
    assert_eq!(before.len(), 2);
    assert!(before.iter().all(|r| r[1].as_str() == "-07.500"));
    let bad = row.and_assert(b, -101, Now);
    let rejected = [
        PositInput::new(&set, 7, Now),
        bad,
        PositInput::new(&set, 9, Now),
    ];
    assert!(matches!(
        db.insert_posits(&rejected),
        Err(InsertError::Row { index: 1, .. })
    ));
    drop(db);
    let inspection = inspect_store(&path).unwrap();
    assert_eq!(inspection.committed_batches, 4); // bootstrap, roles, keys, one typed batch
    assert_eq!(inspection.posits, 7);
    assert_eq!(inspection.ignored_tail_bytes, 0);
    let db = Database::open(&path).unwrap();
    assert_eq!(db.execute_one(EVIDENCE).unwrap().rows, before);
    assert_eq!(db.execute_one(READ).unwrap().row_count, 1);
    let repeated = db.insert_posits_with_options(&rows, with_ids()).unwrap();
    assert_eq!(repeated.inserted, 0);
    assert_eq!(repeated.identities, result.identities);
    drop(db);
    assert_eq!(inspect_store(&path).unwrap(), inspection);
    std::fs::remove_dir_all(&path).unwrap();
}

#[test]
fn competing_typed_and_traqula_writers_share_one_target() {
    let db = Database::memory().unwrap();
    let [m, s, a, b] = seed(&db);
    let set = [
        (m, db.role_ref("metric").unwrap()),
        (s, db.role_ref("segment").unwrap()),
    ];
    let start = std::sync::Barrier::new(2);
    let id = std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            start.wait();
            let row = PositInput::new(&set, 42, Now).and_assert(a, 75, Now);
            db.insert_posits_with_options(&[row], with_ids()).unwrap()
        });
        let options = ExecutionOptions {
            now: Some(fixed()),
            ..Default::default()
        }
        .bind("m", m)
        .bind("s", s)
        .bind("b", b);
        start.wait();
        db.execute_with_options(
            "add posit [{($m, metric), ($s, segment)}, 42, @NOW] and assert by $b with 25% at @NOW;",
            options,
        ).unwrap();
        writer.join().unwrap().identities.unwrap()[0].target
    });
    let targets = db.execute_one(READ).unwrap();
    assert_eq!(targets.row_count, 1);
    assert_eq!(targets.rows[0][0].as_str(), id.id().to_string());
    assert_eq!(db.execute_one(EVIDENCE).unwrap().row_count, 2);
}
