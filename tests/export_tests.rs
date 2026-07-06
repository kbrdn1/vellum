//! Unit tests for the pure `export` module (#17): serialise a `QueryResult`
//! to CSV / JSON. No I/O — the CLI and TUI own the file write. Golden output:
//! CSV as an exact string (the `csv` crate's quoting is the contract), JSON
//! parsed back to a `serde_json::Value` so the round-trip is structural.

use serde_json::json;
use vellum::export::{to_csv, to_json};
use vellum::model::{Column, QueryResult, TypeKind, Value};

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
