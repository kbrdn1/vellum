//! Interactive TUI runtime: take over the terminal, render the result table,
//! and pump key events into the app until the user quits. The event loop is
//! thin glue over the pure `App` state machine (tested in `tui_app_tests.rs`)
//! and ratatui's `view` render. Its one piece of logic — the key→action
//! mapping — is factored into the pure [`key_action`] (tested in
//! `tui_runtime_tests.rs`); only the irreducible draw/read/quit glue needs a
//! real terminal and is left to the manual Phase 0 gate.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind};

use crate::driver::Driver;
use crate::error::{Result, VellumError};
use crate::export;
use crate::model::{Backend, QueryResult};
use crate::tui::app::{App, ExportKind, PageTarget};
use crate::tui::state::sidebar::RelationRef;
use crate::tui::view;

/// Launch the scrollable table UI over `result`. Enters raw mode + the
/// alternate screen, renders until the user quits (`q` / `Esc`), and restores
/// the terminal on the way out — including on error.
pub fn run(result: QueryResult) -> Result<()> {
  let mut app = App::new(result);
  // If init fails *after* enabling raw mode / the alternate screen, restore
  // (best-effort) before propagating so the user's terminal isn't left broken.
  let mut terminal = match ratatui::try_init() {
    Ok(terminal) => terminal,
    Err(e) => {
      let _ = ratatui::try_restore();
      return Err(e.into());
    }
  };
  let outcome = event_loop(&mut terminal, &mut app);
  ratatui::try_restore()?;
  outcome
}

/// Launch the interactive browse UI over `driver`: render the schema sidebar +
/// result table, and on each navigation drain the [`PageTarget`] and fetch that
/// page read-only. Restores the terminal on the way out, including on a fetch
/// error (so a query failure can't leave the terminal in raw mode). Takes a
/// `Box<dyn Driver>` so any backend (SQLite by `--db`, or a named PG / MySQL /
/// SQLite connection by `--conn`) browses through the one loop.
pub async fn browse(driver: Box<dyn Driver>, mut app: App) -> Result<()> {
  let mut terminal = match ratatui::try_init() {
    Ok(terminal) => terminal,
    Err(e) => {
      let _ = ratatui::try_restore();
      return Err(e.into());
    }
  };
  let outcome = browse_loop(&mut terminal, &*driver, &mut app).await;
  ratatui::try_restore()?;
  outcome
}

/// Browse event loop: draw, read a key, dispatch, then service one pending page
/// fetch. All coordination lives in [`App::take_page_target`]; this loop only
/// turns the target into a query and feeds the rows back. Manual Phase-1 gate.
async fn browse_loop(terminal: &mut ratatui::DefaultTerminal, driver: &dyn Driver, app: &mut App) -> Result<()> {
  loop {
    terminal.draw(|frame| view::render(frame, &*app))?;
    if let Event::Key(key) = event::read()? {
      if key.kind == KeyEventKind::Press {
        if let Some(c) = key_action(key.code) {
          app.on_key(c);
        }
      }
    }
    if let Some(target) = app.take_page_target() {
      let sql = page_sql(driver.backend(), &target);
      let result = driver.query(&sql).await;
      apply_fetch(app, sql, result, &target.relation);
    }
    if let Some(kind) = app.take_export_request() {
      service_export(app, kind);
    }
    if app.should_quit() {
      break;
    }
  }
  Ok(())
}

/// Route a finished browse fetch back into `App`. On success, record the query
/// that ran and feed the rows in (which clears any prior error); on failure,
/// stash the error on the status line and **return normally** so the browse
/// loop keeps going — a query error must never end the session (#85). Pure over
/// `App` state (no terminal / no I/O), so the routing is unit-tested.
pub fn apply_fetch(app: &mut App, sql: String, result: Result<QueryResult>, relation: &RelationRef) {
  match result {
    Ok(rows) => {
      app.set_displayed_query(sql);
      app.apply_page(rows); // also clears any prior fetch error
    }
    Err(e) => {
      app.set_fetch_error(format!("{}.{}: {e}", relation.schema, relation.relation));
      app.clear_page(); // don't leave the old relation's rows under the new title
    }
  }
}

/// Service a pending export intent: write the displayed result under the
/// process working directory. A working directory we cannot read is reported
/// like any other export failure — never propagated.
fn service_export(app: &mut App, kind: ExportKind) {
  match std::env::current_dir() {
    Ok(dir) => export_result(app, &dir, kind),
    Err(e) => app.set_export_status(format!("export failed: {e}")),
  }
}

/// Serialise the currently-displayed result and write it under `base` (#102),
/// reporting the outcome on the App's status line. Never propagates: an export
/// failure must no more end the session than a fetch failure does (#85).
///
/// The file is named after the open relation ([`export_file_name`]) and an
/// existing one is **refused, never overwritten** — the name is auto-generated,
/// so the user never consciously consented to a clobber.
pub fn export_result(app: &mut App, base: &Path, kind: ExportKind) {
  let name = export_file_name(app.current_relation(), kind);
  let path = base.join(&name);
  let (rendered, rows) = {
    let result = app.table().result();
    let rendered = match kind {
      ExportKind::Csv => export::to_csv(result),
      ExportKind::Json => export::to_json(result),
    };
    (rendered, result.rows.len())
  };
  // `create_new` is the guard, not an `exists()` check before the write: it is
  // atomic (no TOCTOU window) and it refuses *any* existing entry, including a
  // symlink. `Path::exists()` follows links and reports `false` for a dangling
  // one, so the write would have created the link's target — outside `base`.
  let written = rendered.and_then(|text| {
    fs::OpenOptions::new()
      .write(true)
      .create_new(true)
      .open(&path)
      .and_then(|mut file| file.write_all(text.as_bytes()))
      .map_err(Into::into)
  });
  match written {
    Ok(()) => app.set_export_status(format!("wrote {name} ({rows} rows)")),
    Err(e) if is_already_exists(&e) => app.set_export_status(format!("{name} already exists — not overwritten")),
    Err(e) => app.set_export_status(format!("{name}: {e}")),
  }
}

/// Whether a failed export is the "the file is already there" case — the
/// refusal we report specifically, rather than as a generic failure.
fn is_already_exists(error: &VellumError) -> bool {
  matches!(error, VellumError::Io(e) if e.kind() == io::ErrorKind::AlreadyExists)
}

/// The auto-generated export file name for the open relation:
/// `[<schema>.]<relation>.<ext>`, or `result.<ext>` when no relation is open
/// (one-shot / query mode). Every segment is sanitised to `[A-Za-z0-9._-]`, so
/// a hostile identifier cannot carry a path separator out of the base dir —
/// the same defensive stance the SQL paths take when quoting one. Pure.
pub fn export_file_name(relation: Option<&RelationRef>, kind: ExportKind) -> String {
  let ext = match kind {
    ExportKind::Csv => "csv",
    ExportKind::Json => "json",
  };
  let stem = relation
    .map(|r| {
      [r.schema.as_str(), r.relation.as_str()]
        .into_iter()
        .filter(|segment| !segment.is_empty())
        .map(sanitise_segment)
        .collect::<Vec<_>>()
        .join(".")
    })
    .unwrap_or_default();
  let stem = if stem.is_empty() { "result" } else { &stem };
  format!("{stem}.{ext}")
}

/// Map anything outside `[A-Za-z0-9._-]` to `_`.
fn sanitise_segment(segment: &str) -> String {
  segment
    .chars()
    .map(|c| {
      if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
        c
      } else {
        '_'
      }
    })
    .collect()
}

/// Build the read-only page query for a browse fetch: `SELECT * FROM
/// <schema>.<relation> [ORDER BY …] LIMIT n OFFSET m`. Identifiers are quoted
/// for `backend`'s dialect (ANSI double quotes for Postgres / SQLite, backticks
/// for MySQL) with the quote char doubled, so a name like `a"b` can't break out
/// of the quoting. Pure — tested in `tui_runtime_tests.rs`.
pub fn page_sql(backend: Backend, target: &PageTarget) -> String {
  let table = quote_qualified(backend, &target.relation.schema, &target.relation.relation);
  let order = target
    .order_by
    .as_deref()
    .map(|clause| format!(" {clause}"))
    .unwrap_or_default();
  format!(
    "SELECT * FROM {table}{order} LIMIT {} OFFSET {}",
    target.limit, target.offset
  )
}

/// Quote a `schema.relation` identifier for `backend`'s dialect (schema omitted
/// when empty).
fn quote_qualified(backend: Backend, schema: &str, relation: &str) -> String {
  let relation = backend.quote_ident(relation);
  if schema.is_empty() {
    relation
  } else {
    format!("{}.{relation}", backend.quote_ident(schema))
  }
}

/// Map a key press to the `App::on_key` character it triggers, or `None` when
/// the key is unbound. Pure (no terminal), so the arrow/`Esc` aliasing is
/// testable without a pty: `Char(c)` passes through, the arrows alias the vim
/// motions (`←`→`h`, `→`→`l`, `↑`→`k`, `↓`→`j`), `Esc` quits like `q`, and
/// anything else is `None`.
pub fn key_action(code: KeyCode) -> Option<char> {
  match code {
    KeyCode::Char(c) => Some(c),
    // Enter / Tab carry the App's open-relation and focus-toggle actions; the
    // pure state machine already speaks `'\n'` / `'\t'`.
    KeyCode::Enter => Some('\n'),
    KeyCode::Tab => Some('\t'),
    KeyCode::Left => Some('h'),
    KeyCode::Right => Some('l'),
    KeyCode::Up => Some('k'),
    KeyCode::Down => Some('j'),
    KeyCode::Esc => Some('q'),
    _ => None,
  }
}

/// Draw / read-key / dispatch until `app` asks to quit. Key handling is the
/// pure [`key_action`]; this loop only wires it to the terminal.
fn event_loop(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> Result<()> {
  loop {
    terminal.draw(|frame| view::render(frame, &*app))?;
    if let Event::Key(key) = event::read()? {
      if key.kind == KeyEventKind::Press {
        if let Some(c) = key_action(key.code) {
          app.on_key(c);
        }
      }
    }
    if app.should_quit() {
      break;
    }
  }
  Ok(())
}
