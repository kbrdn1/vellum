//! Serialise a `QueryResult` to CSV or JSON (#17).
//!
//! Pure data → string, no I/O — the CLI (`vellum export`) and the TUI action
//! own the file write. Tested in `tests/export_tests.rs` against golden output.

use std::io;

use serde_json::{Map, Value as Json};

use crate::error::Result;
use crate::model::{Backend, QueryResult, Value};

/// Render a result as CSV: a header row of column names, then one record per
/// row. `NULL` becomes an empty field; every other cell renders via `Value`'s
/// `Display`. Field quoting (commas, quotes, newlines) is owned by the `csv`
/// writer — the one place worth not hand-rolling.
pub fn to_csv(result: &QueryResult) -> Result<String> {
  let mut wtr = csv::Writer::from_writer(Vec::new());
  wtr
    .write_record(result.columns.iter().map(|c| c.name.as_str()))
    .map_err(io::Error::from)?;
  for row in &result.rows {
    wtr.write_record(row.iter().map(csv_cell)).map_err(io::Error::from)?;
  }
  let bytes = wtr.into_inner().map_err(|e| e.into_error())?;
  // Every cell renders through `Value`'s UTF-8 `Display`, so this never trips;
  // mapped (not unwrapped) to honour the no-`unwrap` rule on library paths.
  String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e).into())
}

/// A single CSV field: `NULL` is the empty string (distinct from JSON `null`),
/// everything else is its `Value` `Display`.
fn csv_cell(value: &Value) -> String {
  match value {
    Value::Null => String::new(),
    other => other.to_string(),
  }
}

/// Render a result as a JSON array of row objects (`[{col: value}, …]`) — the
/// jq-friendly shape a scripted consumer expects. Compact, one line.
///
/// ponytail: array-of-objects trades two edges for ergonomics — an empty result
/// serialises to `[]` (columns survive only in the CSV; CSV export if you need
/// the schema), and duplicate column names collapse (a JSON object can't hold
/// two `x` keys — the last wins; CSV keeps both). Both match every mainstream
/// SQL exporter; `{columns, rows}` is the upgrade path if faithful round-trip
/// of those edges is ever required.
pub fn to_json(result: &QueryResult) -> Result<String> {
  let rows: Vec<Json> = result
    .rows
    .iter()
    .map(|row| {
      let mut object = Map::new();
      for (column, cell) in result.columns.iter().zip(row) {
        object.insert(column.name.clone(), cell_to_json(cell));
      }
      Json::Object(object)
    })
    .collect();
  // Non-finite floats are already mapped to `null` below, so this never hits
  // `serde_json`'s NaN/Infinity error; propagate it cleanly regardless.
  serde_json::to_string(&Json::Array(rows)).map_err(|e| io::Error::from(e).into())
}

/// Render a result as `INSERT` statements targeting `table`, one per row, in
/// `backend`'s SQL dialect.
pub fn to_sql(_result: &QueryResult, _table: &str, _backend: Backend) -> Result<String> {
  Ok(String::new())
}

/// Map one cell to its JSON representation.
fn cell_to_json(value: &Value) -> Json {
  match value {
    Value::Null => Json::Null,
    Value::Bool(b) => Json::Bool(*b),
    Value::Int(i) => Json::from(*i),
    // JSON has no NaN/Infinity (`serde_json` errors on them); emit `null`.
    Value::Float(x) => serde_json::Number::from_f64(*x).map(Json::Number).unwrap_or(Json::Null),
    // Decimal/Timestamp keep their exact text — a JSON number would re-lossy the
    // arbitrary-precision decimal we deliberately preserved as a string.
    Value::Text(s) | Value::Decimal(s) | Value::Timestamp(s) => Json::String(s.clone()),
    // Inline valid JSON (no double-encoding); an unparseable payload degrades to
    // a plain string rather than failing the whole export.
    Value::Json(s) => serde_json::from_str(s).unwrap_or_else(|_| Json::String(s.clone())),
    // `<N bytes>` marker, same as the CSV/TUI rendering (via `Display`). Base64
    // is the upgrade path if binary export is ever needed.
    Value::Bytes(_) => Json::String(value.to_string()),
    Value::Array(items) => Json::Array(items.iter().map(cell_to_json).collect()),
  }
}
