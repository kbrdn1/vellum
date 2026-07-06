//! Serialise a `QueryResult` to CSV or JSON (#17).
//!
//! Pure data → string, no I/O — the CLI (`vellum export`) and the TUI action
//! own the file write. Tested in `tests/export_tests.rs` against golden output.

use crate::error::Result;
use crate::model::QueryResult;

/// Render a result as CSV: a header row of column names, then one record per
/// row. `NULL` becomes an empty field; every other cell renders via `Value`'s
/// `Display`. Field quoting (commas, quotes, newlines) is owned by the `csv`
/// writer.
pub fn to_csv(_result: &QueryResult) -> Result<String> {
  Ok(String::new())
}

/// Render a result as a JSON array of row objects (`[{col: value}, …]`) — the
/// jq-friendly shape a scripted consumer expects.
pub fn to_json(_result: &QueryResult) -> Result<String> {
  Ok(String::new())
}
