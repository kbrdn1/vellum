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
///
/// A static `.sql` dump can't use bound parameters, so values are literals —
/// rigorous per-dialect escaping (not "always parametrise", which governs the
/// live-write path) is how injection/data-integrity is honoured here: a value
/// that closes its quote re-imports as an inert string, never a statement.
/// Identifiers are quoted per dialect via [`Backend::quote_ident`]; the
/// user-supplied `table` may be schema-qualified (`schema.table`), each segment
/// quoted separately. One INSERT per row re-imports more robustly than a single
/// multi-row statement. Zero rows → empty string.
///
/// ponytail: dialect coverage is exhaustive over `Backend` (the match won't
/// compile if an engine is added without handling it) — no silent wrong-SQL
/// path. `Json` is emitted as a string literal (a PG `jsonb` column casts it on
/// insert); a Postgres array becomes an escaped `ARRAY[…]` constructor.
pub fn to_sql(result: &QueryResult, table: &str, backend: Backend) -> Result<String> {
  let table_ident = quote_qualified(table, backend);
  let columns = result
    .columns
    .iter()
    .map(|c| backend.quote_ident(&c.name))
    .collect::<Vec<_>>()
    .join(", ");
  let mut body = String::new();
  for row in &result.rows {
    let values = row
      .iter()
      .map(|v| sql_literal(v, backend))
      .collect::<Vec<_>>()
      .join(", ");
    body.push_str(&format!("INSERT INTO {table_ident} ({columns}) VALUES ({values});\n"));
  }
  // pg_dump-style: force the known-good string mode ahead of the inserts so a
  // value with a backslash can't terminate its literal early under a target
  // session with `standard_conforming_strings=off` (the `sql_string` escaping
  // below is correct only when it's on). No header on an empty dump.
  if backend == Backend::Postgres && !body.is_empty() {
    return Ok(format!("SET standard_conforming_strings = on;\n{body}"));
  }
  Ok(body)
}

/// Quote a possibly schema-qualified identifier (`schema.table`) per dialect,
/// quoting each dotted segment — `public.items` → `"public"."items"`, not the
/// single literal `"public.items"` (which targets a table whose name contains a
/// dot). A plain name is a single segment, unchanged.
fn quote_qualified(ident: &str, backend: Backend) -> String {
  ident
    .split('.')
    .map(|seg| backend.quote_ident(seg))
    .collect::<Vec<_>>()
    .join(".")
}

/// One cell as a SQL literal in `backend`'s dialect.
fn sql_literal(value: &Value, backend: Backend) -> String {
  match value {
    Value::Null => "NULL".to_string(),
    Value::Int(i) => i.to_string(),
    // No NaN/Infinity literal in SQL — emit NULL (same as JSON).
    Value::Float(x) if x.is_finite() => x.to_string(),
    Value::Float(_) => "NULL".to_string(),
    // Exact decimal text is already a valid numeric literal.
    Value::Decimal(s) => s.clone(),
    // Postgres is strict about boolean columns; `1`/`0` are fine for SQLite and
    // MySQL (and SQLite never even builds `Bool`).
    Value::Bool(b) => match backend {
      Backend::Postgres => if *b { "TRUE" } else { "FALSE" }.to_string(),
      Backend::Sqlite | Backend::MySql => if *b { "1" } else { "0" }.to_string(),
    },
    Value::Text(s) | Value::Timestamp(s) => sql_string(s, backend),
    // A jsonb column casts a string literal on insert; keep the raw text.
    Value::Json(s) => sql_string(s, backend),
    // Blob literal: standard `X'…'` on SQLite/MySQL, bytea hex input on PG.
    Value::Bytes(bytes) => {
      let hex = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
      match backend {
        Backend::Postgres => format!("'\\x{hex}'"),
        Backend::Sqlite | Backend::MySql => format!("X'{hex}'"),
      }
    }
    // Arrays are Postgres-only. Emit the `ARRAY[…]` constructor so each element
    // is escaped as its own literal (a text element with a comma/quote/`NULL`
    // survives re-import — `Value`'s array `Display` is not round-trippable). An
    // empty array can't infer its type as `ARRAY[]`, so fall back to the `'{}'`
    // literal, which defers to the column type on insert.
    Value::Array(items) if items.is_empty() => sql_string("{}", backend),
    Value::Array(items) => {
      let elements = items
        .iter()
        .map(|item| sql_literal(item, backend))
        .collect::<Vec<_>>()
        .join(", ");
      format!("ARRAY[{elements}]")
    }
  }
}

/// Quote and escape a string literal for `backend`. Every dialect doubles the
/// single quote (`'` → `''`); MySQL's default mode also treats `\` as an escape,
/// so it must be doubled there (SQLite/Postgres leave it literal).
fn sql_string(s: &str, backend: Backend) -> String {
  let escaped = match backend {
    Backend::MySql => s.replace('\\', "\\\\").replace('\'', "''"),
    Backend::Postgres | Backend::Sqlite => s.replace('\'', "''"),
  };
  format!("'{escaped}'")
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
