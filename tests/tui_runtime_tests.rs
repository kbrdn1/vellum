//! Tests for the interactive runtime's pure key→action mapping. The full
//! event loop (draw / read / quit) needs a real terminal and is left to the
//! manual Phase 0 gate; `key_action` is the one piece of logic in it, and it is
//! pure — so the arrow/`Esc` aliasing is pinned here without a pty.

use ratatui::crossterm::event::KeyCode;
use vellum::driver::Capabilities;
use vellum::error::VellumError;
use vellum::model::catalog::{Catalog, Database, Relation, RelationKind, Schema};
use vellum::model::{Backend, Column, QueryResult, TypeKind, Value};
use vellum::tui::app::{App, PageTarget};
use vellum::tui::runtime::{apply_fetch, key_action, page_sql};
use vellum::tui::state::sidebar::RelationRef;

#[test]
fn char_keys_pass_through_unchanged() {
  for c in ['j', 'k', 'g', 'G', 'h', 'l', 'q', 'x', 'Z'] {
    assert_eq!(key_action(KeyCode::Char(c)), Some(c), "Char({c}) should pass through");
  }
}

#[test]
fn arrow_keys_alias_the_vim_motions() {
  assert_eq!(key_action(KeyCode::Left), Some('h'));
  assert_eq!(key_action(KeyCode::Right), Some('l'));
  assert_eq!(key_action(KeyCode::Up), Some('k'));
  assert_eq!(key_action(KeyCode::Down), Some('j'));
}

#[test]
fn esc_quits_like_q() {
  assert_eq!(key_action(KeyCode::Esc), Some('q'));
}

#[test]
fn enter_and_tab_carry_the_open_relation_and_focus_actions() {
  // Browse needs these: Enter opens the selected relation, Tab toggles focus —
  // the App already speaks `'\n'` / `'\t'`.
  assert_eq!(key_action(KeyCode::Enter), Some('\n'));
  assert_eq!(key_action(KeyCode::Tab), Some('\t'));
}

#[test]
fn unbound_keys_map_to_none() {
  // A representative sample of keys with no action — they must not be silently
  // turned into a motion.
  for code in [
    KeyCode::Backspace,
    KeyCode::Home,
    KeyCode::End,
    KeyCode::PageUp,
    KeyCode::PageDown,
    KeyCode::Delete,
    KeyCode::Insert,
    KeyCode::F(1),
  ] {
    assert_eq!(key_action(code), None, "{code:?} should be unbound");
  }
}

// ── Page query builder (#83) ──────────────────────────────────────────────

fn target(schema: &str, relation: &str, order_by: Option<&str>, limit: usize, offset: usize) -> PageTarget {
  PageTarget {
    relation: RelationRef {
      database: "main".into(),
      schema: schema.into(),
      relation: relation.into(),
    },
    limit,
    offset,
    order_by: order_by.map(str::to_string),
  }
}

#[test]
fn page_sql_qualifies_and_bounds_the_select() {
  let sql = page_sql(Backend::Sqlite, &target("main", "users", None, 51, 0));
  assert_eq!(sql, r#"SELECT * FROM "main"."users" LIMIT 51 OFFSET 0"#);
}

#[test]
fn page_sql_splices_the_order_by_before_the_limit() {
  let sql = page_sql(
    Backend::Sqlite,
    &target("main", "users", Some(r#"ORDER BY "name" ASC"#), 51, 50),
  );
  assert_eq!(
    sql,
    r#"SELECT * FROM "main"."users" ORDER BY "name" ASC LIMIT 51 OFFSET 50"#
  );
}

#[test]
fn page_sql_quotes_identifiers_so_a_quote_cannot_break_out() {
  let sql = page_sql(Backend::Sqlite, &target("main", r#"a"b"#, None, 10, 0));
  assert_eq!(sql, r#"SELECT * FROM "main"."a""b" LIMIT 10 OFFSET 0"#);
}

#[test]
fn page_sql_omits_the_schema_when_empty() {
  let sql = page_sql(Backend::Sqlite, &target("", "users", None, 10, 0));
  assert_eq!(sql, r#"SELECT * FROM "users" LIMIT 10 OFFSET 0"#);
}

#[test]
fn page_sql_quotes_identifiers_per_backend() {
  // MySQL's default mode reads `"` as a string literal, so a Postgres/SQLite
  // double quote would turn the table name into a string and the query would
  // fail the moment a relation is opened on a `--conn` MySQL. Identifiers must
  // be backtick-quoted, with an embedded backtick doubled. Regression guard for
  // multi-backend browse (#95).
  let sql = page_sql(Backend::MySql, &target("app", "users", None, 10, 0));
  assert_eq!(sql, "SELECT * FROM `app`.`users` LIMIT 10 OFFSET 0");

  let sql = page_sql(Backend::MySql, &target("app", "a`b", None, 10, 0));
  assert_eq!(sql, "SELECT * FROM `app`.`a``b` LIMIT 10 OFFSET 0");
}

// ── Fetch routing (#85) ────────────────────────────────────────────────────

/// A browse `App` (one table so `apply_page` has a paginator to feed).
fn browse_app() -> App {
  let catalog = Catalog {
    databases: vec![Database {
      name: "main".into(),
      schemas: vec![Schema {
        name: String::new(),
        relations: vec![Relation {
          name: "users".into(),
          kind: RelationKind::Table,
          columns: vec![],
          foreign_keys: vec![],
        }],
      }],
    }],
  };
  let caps = Capabilities {
    explain: true,
    schemas: false,
    foreign_keys: true,
  };
  App::browse(catalog, caps, Backend::Sqlite, false)
}

fn rel(schema: &str, relation: &str) -> RelationRef {
  RelationRef {
    database: "main".into(),
    schema: schema.into(),
    relation: relation.into(),
  }
}

#[test]
fn apply_fetch_surfaces_the_error_and_keeps_the_session_on_failure() {
  // The whole point of #85: a page-query failure must NOT ride `?` out of the
  // loop and end the TUI. `apply_fetch` records it and returns normally.
  let mut app = browse_app();
  apply_fetch(
    &mut app,
    r#"SELECT * FROM "public"."orders""#.into(),
    Err(VellumError::Driver("no such table: orders".into())),
    &rel("public", "orders"),
  );
  let err = app.fetch_error().expect("the failure is surfaced");
  assert!(err.contains("public.orders"), "names the relation: {err:?}");
  assert!(err.contains("no such table"), "carries the driver message: {err:?}");
  assert!(!app.should_quit(), "the session stays alive after a failed fetch");
  assert_eq!(
    app.displayed_query(),
    None,
    "a failed fetch is not recorded as the displayed query"
  );
}

#[test]
fn apply_fetch_clears_the_error_and_records_the_query_on_success() {
  let mut app = browse_app();
  app.set_fetch_error("stale error from a prior page".into());
  let result = QueryResult {
    columns: vec![Column {
      name: "id".into(),
      kind: TypeKind::Int,
    }],
    rows: vec![vec![Value::Int(1)]],
    affected: None,
  };
  apply_fetch(
    &mut app,
    r#"SELECT * FROM "main"."users""#.into(),
    Ok(result),
    &rel("", "users"),
  );
  assert_eq!(app.fetch_error(), None, "a successful fetch clears the prior error");
  assert_eq!(
    app.displayed_query(),
    Some(r#"SELECT * FROM "main"."users""#),
    "records the query it ran"
  );
  assert_eq!(
    app.page_loaded_label().as_deref(),
    Some("1"),
    "the page rows are applied"
  );
}

#[test]
fn apply_fetch_clears_the_stale_page_on_failure() {
  // A good page of `users` is showing, then opening `orders` fails to fetch:
  // the old `users` rows must not linger under the new relation's title (codex
  // #91 P2). The displayed page is cleared alongside recording the error.
  let mut app = browse_app();
  apply_fetch(
    &mut app,
    r#"SELECT * FROM "main"."users""#.into(),
    Ok(QueryResult {
      columns: vec![Column {
        name: "id".into(),
        kind: TypeKind::Int,
      }],
      rows: vec![vec![Value::Int(1)], vec![Value::Int(2)]],
      affected: None,
    }),
    &rel("", "users"),
  );
  assert_eq!(app.page_loaded_label().as_deref(), Some("2"), "two rows are showing");

  apply_fetch(
    &mut app,
    r#"SELECT * FROM "public"."orders""#.into(),
    Err(VellumError::Driver("no such table: orders".into())),
    &rel("public", "orders"),
  );
  assert!(app.fetch_error().is_some(), "the error is recorded");
  assert_eq!(
    app.page_loaded_label().as_deref(),
    Some("0"),
    "the stale page is cleared, not left under the new title"
  );
  assert_eq!(
    app.displayed_query(),
    None,
    "the old successful SQL is cleared too — not shown over an empty grid"
  );
}

// ── Export action (#102) ───────────────────────────────────────────────────

use std::fs;
use tempfile::TempDir;
use vellum::tui::app::ExportKind;
use vellum::tui::runtime::{export_file_name, export_result};

/// A browse `App` with `relation` open and one page of rows applied — the state
/// an export dumps from. `schema` may be empty (SQLite-style, no schema level).
fn opened_browse(schema: &str, relation: &str, rows: usize) -> App {
  let catalog = Catalog {
    databases: vec![Database {
      name: "main".into(),
      schemas: vec![Schema {
        name: schema.into(),
        relations: vec![Relation {
          name: relation.into(),
          kind: RelationKind::Table,
          columns: vec![],
          foreign_keys: vec![],
        }],
      }],
    }],
  };
  let caps = Capabilities {
    explain: true,
    schemas: !schema.is_empty(),
    foreign_keys: true,
  };
  let mut app = App::browse(catalog, caps, Backend::Sqlite, false);
  app.on_key(' '); // expand the database
                   // Enter opens a relation and toggles a schema node, so at most one extra
                   // round is needed when the engine has a schema level. Bounded so a sidebar
                   // regression fails the test instead of hanging it.
  for _ in 0..4 {
    if app.current_relation().is_some() {
      break;
    }
    app.on_key('j');
    app.on_key('\n');
  }
  app.current_relation().expect("the relation is opened");
  app.take_page_target();
  app.apply_page(page(rows));
  app
}

/// An `id`-only result of `rows` rows.
fn page(rows: usize) -> QueryResult {
  QueryResult {
    columns: vec![Column {
      name: "id".into(),
      kind: TypeKind::Int,
    }],
    rows: (0..rows).map(|r| vec![Value::Int(r as i64)]).collect(),
    affected: None,
  }
}

#[test]
fn export_file_name_derives_from_the_open_relation() {
  assert_eq!(
    export_file_name(Some(&rel("public", "users")), ExportKind::Csv),
    "public.users.csv"
  );
  assert_eq!(
    export_file_name(Some(&rel("", "users")), ExportKind::Json),
    "users.json",
    "no schema level (SQLite) drops the prefix"
  );
}

#[test]
fn export_file_name_sanitises_and_falls_back() {
  // A relation name is an arbitrary identifier — the same hostile input the SQL
  // paths quote against. Anything outside [A-Za-z0-9._-] becomes `_`, so the
  // auto-generated name can never carry a path separator out of the base dir.
  assert_eq!(
    export_file_name(Some(&rel("../etc", "pas swd")), ExportKind::Csv),
    ".._etc.pas_swd.csv"
  );
  assert_eq!(
    export_file_name(None, ExportKind::Csv),
    "result.csv",
    "one-shot / query mode has no relation to name the file after"
  );
  assert_eq!(
    export_file_name(Some(&rel("", "")), ExportKind::Json),
    "result.json",
    "an empty name falls back rather than writing a dotfile"
  );
}

#[test]
fn export_writes_the_displayed_page_and_reports_it() {
  let dir = TempDir::new().expect("tempdir");
  let mut app = opened_browse("public", "users", 3);
  export_result(&mut app, dir.path(), ExportKind::Csv);

  let written = fs::read_to_string(dir.path().join("public.users.csv")).expect("the file is written");
  assert_eq!(
    written,
    vellum::export::to_csv(&page(3)).expect("csv"),
    "the file carries the displayed result, serialised by the export core"
  );
  let status = app.export_status().expect("the outcome rides the status line");
  assert!(status.contains("public.users.csv"), "names the file: {status:?}");
  assert!(status.contains('3'), "names the row count: {status:?}");
  assert!(!app.should_quit(), "an export never ends the session");
}

#[test]
fn export_json_writes_the_json_serialisation() {
  let dir = TempDir::new().expect("tempdir");
  let mut app = opened_browse("", "users", 2);
  export_result(&mut app, dir.path(), ExportKind::Json);
  let written = fs::read_to_string(dir.path().join("users.json")).expect("the file is written");
  assert_eq!(written, vellum::export::to_json(&page(2)).expect("json"));
}

#[test]
fn export_refuses_to_overwrite_an_existing_file() {
  // The name is auto-generated, so the user never consciously consented to a
  // clobber — refuse and say so rather than destroy an existing file.
  let dir = TempDir::new().expect("tempdir");
  fs::write(dir.path().join("public.users.csv"), "keep me").expect("seed");
  let mut app = opened_browse("public", "users", 3);
  export_result(&mut app, dir.path(), ExportKind::Csv);

  assert_eq!(
    fs::read_to_string(dir.path().join("public.users.csv")).expect("still there"),
    "keep me",
    "the existing file is left untouched"
  );
  let status = app.export_status().expect("the refusal rides the status line");
  assert!(status.contains("public.users.csv"), "names the file: {status:?}");
  assert!(status.contains("exists"), "says why it refused: {status:?}");
  assert!(!app.should_quit(), "a refused export never ends the session");
}

#[cfg(unix)]
#[test]
fn export_refuses_a_dangling_symlink_instead_of_following_it() {
  // `Path::exists()` follows links and reports `false` for a broken one, so an
  // exists-then-write pair would happily create the *target* — outside the base
  // dir. The write must be atomically exclusive (`create_new`), refusing any
  // existing entry, link included.
  let dir = TempDir::new().expect("tempdir");
  let outside = dir.path().join("outside");
  fs::create_dir(&outside).expect("outside dir");
  let base = dir.path().join("base");
  fs::create_dir(&base).expect("base dir");
  let victim = outside.join("stolen.csv");
  std::os::unix::fs::symlink(&victim, base.join("public.users.csv")).expect("symlink");

  let mut app = opened_browse("public", "users", 3);
  export_result(&mut app, &base, ExportKind::Csv);

  assert!(
    !victim.exists(),
    "the symlink target must not be created outside the base dir"
  );
  let status = app.export_status().expect("the refusal rides the status line");
  assert!(status.contains("exists"), "says why it refused: {status:?}");
}
