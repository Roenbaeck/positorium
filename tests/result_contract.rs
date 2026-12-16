use positorium::{Database, Engine, LiteralFamily, PersistenceMode, ResultCellKind};

#[test]
fn rust_results_use_lossless_structured_cells() {
    let database = Database::new(PersistenceMode::InMemory).unwrap();
    let result = Engine::new(&database)
        .execute_collect(
            "add role value; add posit [{(+item, value)}, +0010.00, '2024-05']; search [{(?found, value), ...}, ?literal, ?time] return ?found, ?literal, ?time;",
        )
        .unwrap();

    assert_eq!(result.rows.len(), 1);
    assert_eq!(result.rows[0][0].kind, ResultCellKind::Thing);
    assert_eq!(result.rows[0][0].family, None);
    assert_eq!(result.rows[0][1].kind, ResultCellKind::Literal);
    assert_eq!(result.rows[0][1].family, Some(LiteralFamily::Decimal));
    assert_eq!(result.rows[0][1].text, "+0010.00");
    assert_eq!(result.rows[0][2].kind, ResultCellKind::Time);
    assert_eq!(result.rows[0][2].text, "2024-05");

    let json = serde_json::to_value(&result).unwrap();
    assert!(json["rows"][0][0].get("family").is_none());
    assert_eq!(json["rows"][0][1]["kind"], "literal");
    assert_eq!(json["rows"][0][1]["family"], "decimal");
    assert_eq!(json["rows"][0][1]["text"], "+0010.00");
    assert!(json["rows"][0][2].get("family").is_none());
    assert!(json.get("row_types").is_none());
}

#[test]
fn each_literal_keeps_its_own_family_in_a_mixed_column() {
    let result = Database::memory()
        .unwrap()
        .execute_one(
            r#"
            add role value;
            add posit [{(+s, value)}, "160", @NOW],
                      [{(+i, value)}, 160, @NOW],
                      [{(+d, value)}, +001.00, @NOW],
                      [{(+c, value)}, -75%, @NOW],
                      [{(+j, value)}, {"count": 160}, @NOW],
                      [{(+t, value)}, '2024-05', @NOW];
            search [{(*, value)}, ?v, *] return ?v;
            "#,
        )
        .unwrap();
    let rows = serde_json::to_value(result.rows).unwrap();
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 6);
    for (text, family) in [
        (r#""160""#, "string"),
        ("160", "integer"),
        ("+001.00", "decimal"),
        ("-75%", "certainty"),
        (r#"{"count": 160}"#, "json"),
        ("'2024-05'", "time"),
    ] {
        assert!(
            rows.contains(&serde_json::json!([{
                "kind": "literal", "text": text, "family": family
            }])),
            "{text} should have family {family}"
        );
    }
}
