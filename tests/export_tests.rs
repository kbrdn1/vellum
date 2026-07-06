//! Unit tests for the pure `export` module (#17): serialise a `QueryResult`
//! to CSV / JSON. No I/O — the CLI and TUI own the file write. Golden output:
//! CSV as an exact string (the `csv` crate's quoting is the contract), JSON
//! parsed back to a `serde_json::Value` so the round-trip is structural.

use serde_json::json;
use vellum::export::{to_csv, to_json, to_sql};
use vellum::model::{Backend, Column, QueryResult, TypeKind, Value};

/// Build a result from column `(name, kind)` pairs and positional rows. The
/// `kind` is incidental to export (cells serialise by value), so the tests pass
/// a plausible one per column.
fn result(columns: &[(&str, TypeKind)], rows: Vec<Vec<Value>>) -> QueryResult {
  QueryResult {
    columns: columns
      .iter()
      .map(|(name, kind)| Column {
        name: (*name).to_string(),
        kind: *kind,
      })
      .collect(),
    rows,
    affected: None,
  }
}

#[test]
fn csv_writes_header_then_rows_in_column_order() {
  let r = result(
    &[("id", TypeKind::Int), ("label", TypeKind::Text)],
    vec![
      vec![Value::Int(1), Value::Text("alpha".into())],
      vec![Value::Int(2), Value::Text("beta".into())],
    ],
  );
  assert_eq!(to_csv(&r).expect("csv"), "id,label\n1,alpha\n2,beta\n");
}

#[test]
fn csv_quotes_commas_quotes_and_newlines() {
  // The heart of CSV correctness: a comma triggers quoting, an embedded quote
  // doubles, an embedded newline stays inside the quoted field. Hand-rolling
  // this is exactly where a naive join corrupts the layout.
  let r = result(
    &[("a", TypeKind::Text), ("b", TypeKind::Text), ("c", TypeKind::Text)],
    vec![vec![
      Value::Text("a,b".into()),
      Value::Text("she said \"hi\"".into()),
      Value::Text("line1\nline2".into()),
    ]],
  );
  assert_eq!(
    to_csv(&r).expect("csv"),
    "a,b,c\n\"a,b\",\"she said \"\"hi\"\"\",\"line1\nline2\"\n"
  );
}

#[test]
fn csv_null_is_an_empty_field() {
  // NULL → empty field (distinct from JSON's `null`). Note an empty TEXT cell
  // is indistinguishable from NULL in CSV — inherent to the format.
  let r = result(
    &[("a", TypeKind::Null), ("b", TypeKind::Text)],
    vec![vec![Value::Null, Value::Text("x".into())]],
  );
  assert_eq!(to_csv(&r).expect("csv"), "a,b\n,x\n");
}

#[test]
fn csv_bytes_render_as_a_length_marker() {
  let r = result(&[("blob", TypeKind::Bytes)], vec![vec![Value::Bytes(vec![1, 2, 3])]]);
  assert_eq!(to_csv(&r).expect("csv"), "blob\n<3 bytes>\n");
}

#[test]
fn csv_of_zero_rows_keeps_the_header() {
  // A columns-but-no-rows result still emits the header — the CSV keeps the
  // schema where the JSON array cannot (see `json_of_zero_rows_is_empty_array`).
  let r = result(&[("id", TypeKind::Int), ("label", TypeKind::Text)], vec![]);
  assert_eq!(to_csv(&r).expect("csv"), "id,label\n");
}

#[test]
fn json_is_an_array_of_objects_in_column_order() {
  let r = result(
    &[("id", TypeKind::Int), ("name", TypeKind::Text)],
    vec![
      vec![Value::Int(1), Value::Text("alpha".into())],
      vec![Value::Int(2), Value::Text("beta".into())],
    ],
  );
  let out = to_json(&r).expect("json");
  // Structural round-trip: parse back and compare, ignoring whitespace.
  let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
  assert_eq!(parsed, json!([{"id": 1, "name": "alpha"}, {"id": 2, "name": "beta"}]));
  // Column order is preserved in the emitted text (`preserve_order`): `id`
  // before `name`, not alphabetised.
  assert!(out.find("id").unwrap() < out.find("name").unwrap());
}

#[test]
fn json_maps_scalar_variants_to_native_types() {
  let r = result(
    &[
      ("i", TypeKind::Int),
      ("f", TypeKind::Float),
      ("b", TypeKind::Bool),
      ("t", TypeKind::Text),
      ("d", TypeKind::Decimal),
      ("ts", TypeKind::Timestamp),
    ],
    vec![vec![
      Value::Int(-7),
      Value::Float(1.5),
      Value::Bool(true),
      Value::Text("hi".into()),
      // Decimal stays a string: a JSON number would re-lossy the exact text.
      Value::Decimal("12345678901234567890.5".into()),
      Value::Timestamp("2026-07-06T00:00:00Z".into()),
    ]],
  );
  let parsed: serde_json::Value = serde_json::from_str(&to_json(&r).expect("json")).unwrap();
  assert_eq!(
    parsed,
    json!([{
      "i": -7,
      "f": 1.5,
      "b": true,
      "t": "hi",
      "d": "12345678901234567890.5",
      "ts": "2026-07-06T00:00:00Z"
    }])
  );
}

#[test]
fn json_null_maps_to_json_null() {
  let r = result(&[("a", TypeKind::Null)], vec![vec![Value::Null]]);
  let parsed: serde_json::Value = serde_json::from_str(&to_json(&r).expect("json")).unwrap();
  assert_eq!(parsed, json!([{"a": null}]));
}

#[test]
fn json_inlines_valid_json_and_falls_back_to_a_string() {
  let r = result(
    &[("ok", TypeKind::Json), ("bad", TypeKind::Json)],
    vec![vec![Value::Json(r#"{"k":1}"#.into()), Value::Json("not json".into())]],
  );
  let parsed: serde_json::Value = serde_json::from_str(&to_json(&r).expect("json")).unwrap();
  // Valid JSON is inlined (not double-encoded); an unparseable payload degrades
  // to a plain string rather than erroring the whole export.
  assert_eq!(parsed, json!([{"ok": {"k": 1}, "bad": "not json"}]));
}

#[test]
fn json_arrays_map_recursively() {
  let r = result(
    &[("xs", TypeKind::Array)],
    vec![vec![Value::Array(vec![
      Value::Int(1),
      Value::Null,
      Value::Text("z".into()),
    ])]],
  );
  let parsed: serde_json::Value = serde_json::from_str(&to_json(&r).expect("json")).unwrap();
  assert_eq!(parsed, json!([{"xs": [1, null, "z"]}]));
}

#[test]
fn json_non_finite_floats_become_null() {
  // JSON has no NaN/Infinity and `serde_json` errors on them; SQLite can hand us
  // one. Emit `null` rather than fail the export.
  let r = result(
    &[("nan", TypeKind::Float), ("inf", TypeKind::Float)],
    vec![vec![Value::Float(f64::NAN), Value::Float(f64::INFINITY)]],
  );
  let parsed: serde_json::Value = serde_json::from_str(&to_json(&r).expect("json")).unwrap();
  assert_eq!(parsed, json!([{"nan": null, "inf": null}]));
}

#[test]
fn json_of_zero_rows_is_empty_array() {
  let r = result(&[("id", TypeKind::Int)], vec![]);
  assert_eq!(to_json(&r).expect("json"), "[]");
}

// --- SQL export (#17, --format sql) --------------------------------------
//
// One `INSERT` per row (re-imports more robustly than one multi-row statement)
// in the source engine's dialect — identifiers, string escaping, bool, and blob
// literals all diverge. Pure string generation, so every dialect is unit-tested
// with no server.

#[test]
fn sql_emits_one_insert_per_row() {
  let r = result(
    &[("id", TypeKind::Int), ("label", TypeKind::Text)],
    vec![
      vec![Value::Int(1), Value::Text("alpha".into())],
      vec![Value::Int(2), Value::Text("beta".into())],
    ],
  );
  assert_eq!(
    to_sql(&r, "items", Backend::Sqlite).expect("sql"),
    "INSERT INTO \"items\" (\"id\", \"label\") VALUES (1, 'alpha');\n\
     INSERT INTO \"items\" (\"id\", \"label\") VALUES (2, 'beta');\n"
  );
}

#[test]
fn sql_escapes_single_quotes_so_a_value_cannot_break_out() {
  // Injection/data-integrity: a value crafted to close the literal and inject a
  // statement must round-trip as an inert string (doubled quote), not run.
  let r = result(
    &[("c", TypeKind::Text)],
    vec![vec![Value::Text("'); DROP TABLE x;--".into())]],
  );
  assert_eq!(
    to_sql(&r, "t", Backend::Sqlite).expect("sql"),
    "INSERT INTO \"t\" (\"c\") VALUES ('''); DROP TABLE x;--');\n"
  );
}

#[test]
fn sql_null_is_a_bare_keyword() {
  let r = result(&[("c", TypeKind::Null)], vec![vec![Value::Null]]);
  assert_eq!(
    to_sql(&r, "t", Backend::Sqlite).expect("sql"),
    "INSERT INTO \"t\" (\"c\") VALUES (NULL);\n"
  );
}

#[test]
fn sql_numbers_and_decimals_are_bare() {
  let r = result(
    &[("i", TypeKind::Int), ("f", TypeKind::Float), ("d", TypeKind::Decimal)],
    vec![vec![
      Value::Int(-7),
      Value::Float(1.5),
      Value::Decimal("12345678901234567890.5".into()),
    ]],
  );
  assert_eq!(
    to_sql(&r, "t", Backend::Sqlite).expect("sql"),
    "INSERT INTO \"t\" (\"i\", \"f\", \"d\") VALUES (-7, 1.5, 12345678901234567890.5);\n"
  );
}

#[test]
fn sql_non_finite_float_is_null() {
  let r = result(&[("f", TypeKind::Float)], vec![vec![Value::Float(f64::NAN)]]);
  assert_eq!(
    to_sql(&r, "t", Backend::Sqlite).expect("sql"),
    "INSERT INTO \"t\" (\"f\") VALUES (NULL);\n"
  );
}

#[test]
fn sql_bool_is_1_0_on_sqlite_and_mysql_but_true_false_on_postgres() {
  let r = result(
    &[("a", TypeKind::Bool), ("b", TypeKind::Bool)],
    vec![vec![Value::Bool(true), Value::Bool(false)]],
  );
  assert!(to_sql(&r, "t", Backend::Sqlite).unwrap().contains("VALUES (1, 0)"));
  assert!(to_sql(&r, "t", Backend::MySql).unwrap().contains("VALUES (1, 0)"));
  // Postgres is strict about boolean columns — `1` would be rejected.
  assert!(to_sql(&r, "t", Backend::Postgres)
    .unwrap()
    .contains("VALUES (TRUE, FALSE)"));
}

#[test]
fn sql_identifiers_follow_the_dialect() {
  let r = result(&[("id", TypeKind::Int)], vec![vec![Value::Int(1)]]);
  // Postgres/SQLite: ANSI double quotes. MySQL: backticks (its default mode
  // reads `"` as a string literal). Postgres output leads with a `SET` header,
  // so match on `contains` rather than `starts_with`.
  assert!(to_sql(&r, "t", Backend::Postgres)
    .unwrap()
    .contains("INSERT INTO \"t\" (\"id\")"));
  assert!(to_sql(&r, "t", Backend::MySql)
    .unwrap()
    .starts_with("INSERT INTO `t` (`id`)"));
}

#[test]
fn sql_escapes_the_table_name_identifier() {
  // The table name is user input (`--table`) — it must be escaped as an
  // identifier too, or it is an injection vector.
  let r = result(&[("id", TypeKind::Int)], vec![vec![Value::Int(1)]]);
  assert!(to_sql(&r, "weird\"tbl", Backend::Postgres)
    .unwrap()
    .contains("INSERT INTO \"weird\"\"tbl\""));
  assert!(to_sql(&r, "weird`tbl", Backend::MySql)
    .unwrap()
    .starts_with("INSERT INTO `weird``tbl`"));
}

#[test]
fn sql_mysql_doubles_backslashes_but_ansi_engines_do_not() {
  // MySQL's default mode treats `\` as an escape in string literals, so it must
  // be doubled; SQLite/Postgres leave it literal (only `'` doubles).
  let r = result(&[("c", TypeKind::Text)], vec![vec![Value::Text("a\\b".into())]]);
  assert!(to_sql(&r, "t", Backend::MySql).unwrap().contains("VALUES ('a\\\\b')"));
  assert!(to_sql(&r, "t", Backend::Sqlite).unwrap().contains("VALUES ('a\\b')"));
}

#[test]
fn sql_blob_is_a_hex_literal_per_dialect() {
  let r = result(&[("b", TypeKind::Bytes)], vec![vec![Value::Bytes(vec![0x00, 0xff])]]);
  // SQLite/MySQL: standard `X'…'` blob literal. Postgres: bytea hex input.
  assert!(to_sql(&r, "t", Backend::Sqlite).unwrap().contains("VALUES (X'00ff')"));
  assert!(to_sql(&r, "t", Backend::MySql).unwrap().contains("VALUES (X'00ff')"));
  assert!(to_sql(&r, "t", Backend::Postgres)
    .unwrap()
    .contains("VALUES ('\\x00ff')"));
}

#[test]
fn sql_timestamp_and_json_are_string_literals() {
  let r = result(
    &[("ts", TypeKind::Timestamp), ("j", TypeKind::Json)],
    vec![vec![
      Value::Timestamp("2026-07-06T00:00:00Z".into()),
      Value::Json(r#"{"k":1}"#.into()),
    ]],
  );
  assert_eq!(
    to_sql(&r, "t", Backend::Sqlite).expect("sql"),
    "INSERT INTO \"t\" (\"ts\", \"j\") VALUES ('2026-07-06T00:00:00Z', '{\"k\":1}');\n"
  );
}

#[test]
fn sql_of_zero_rows_is_empty() {
  let r = result(&[("id", TypeKind::Int)], vec![]);
  assert_eq!(to_sql(&r, "t", Backend::Sqlite).expect("sql"), "");
}

#[test]
fn sql_quotes_each_segment_of_a_schema_qualified_table() {
  // `--table public.items` targets schema `public`, table `items` — each
  // segment quotes separately, or the INSERT hits a table literally named
  // `public.items`.
  let r = result(&[("id", TypeKind::Int)], vec![vec![Value::Int(1)]]);
  assert!(to_sql(&r, "public.items", Backend::Postgres)
    .unwrap()
    .contains("INSERT INTO \"public\".\"items\" (\"id\")"));
  assert!(to_sql(&r, "app.users", Backend::MySql)
    .unwrap()
    .starts_with("INSERT INTO `app`.`users` (`id`)"));
  // An unqualified name is unchanged (a single segment).
  assert!(to_sql(&r, "items", Backend::Postgres)
    .unwrap()
    .contains("INSERT INTO \"items\" (\"id\")"));
}

#[test]
fn sql_postgres_array_uses_a_constructor_with_escaped_elements() {
  // A `text[]` element with a comma / quote must survive re-import — the ANSI
  // `ARRAY[…]` constructor escapes each element as its own literal (NULL bare).
  let r = result(
    &[("tags", TypeKind::Array)],
    vec![vec![Value::Array(vec![
      Value::Text("a,b".into()),
      Value::Null,
      Value::Text("it's".into()),
    ])]],
  );
  assert_eq!(
    to_sql(&r, "t", Backend::Postgres).expect("sql"),
    "SET standard_conforming_strings = on;\n\
     INSERT INTO \"t\" (\"tags\") VALUES (ARRAY['a,b', NULL, 'it''s']);\n"
  );
}

#[test]
fn sql_postgres_forces_standard_conforming_strings() {
  // pg_dump-style: a leading `SET` pins the known-good string mode, so a value
  // with a backslash can't terminate the literal early under a target session
  // with `standard_conforming_strings=off`. Backslashes then stay literal (no
  // doubling); SQLite/MySQL get no such header.
  let r = result(&[("c", TypeKind::Text)], vec![vec![Value::Text("a\\b".into())]]);
  let pg = to_sql(&r, "t", Backend::Postgres).expect("sql");
  assert!(pg.starts_with("SET standard_conforming_strings = on;\n"));
  assert!(pg.contains("VALUES ('a\\b')"));
  assert!(!to_sql(&r, "t", Backend::Sqlite)
    .unwrap()
    .contains("standard_conforming_strings"));
}

#[test]
fn sql_postgres_empty_array_is_the_braces_literal() {
  // `ARRAY[]` can't infer its type in Postgres; the `'{}'` literal defers to the
  // column type on insert.
  let r = result(&[("tags", TypeKind::Array)], vec![vec![Value::Array(vec![])]]);
  assert!(to_sql(&r, "t", Backend::Postgres).unwrap().contains("VALUES ('{}')"));
}
