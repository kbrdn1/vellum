//! State-machine tests for the TUI result table — ratatui-free: they assert
//! navigation and quit *state*, never pixels (CLAUDE.md TUI test taxonomy).
//! The pixel/render path is smoke-tested separately in `tui_view_tests.rs`.

use vellum::model::{Backend, Column, QueryResult, TypeKind, Value};
use vellum::tui::app::App;

/// A `cols`×`rows` result grid; each cell holds its flattened `row*cols+col`
/// index so assertions can stay specific without a real database.
fn grid(cols: usize, rows: usize) -> QueryResult {
  let columns = (0..cols)
    .map(|c| Column {
      name: format!("c{c}"),
      kind: TypeKind::Int,
    })
    .collect();
  let rows = (0..rows)
    .map(|r| (0..cols).map(|c| Value::Int((r * cols + c) as i64)).collect())
    .collect();
  QueryResult {
    columns,
    rows,
    affected: None,
  }
}

#[test]
fn on_key_j_advances_cursor() {
  let mut app = App::new(grid(2, 3));
  assert_eq!(app.table().selected(), 0);
  app.on_key('j');
  assert_eq!(app.table().selected(), 1);
}

#[test]
fn on_key_j_is_bounded_at_last_row() {
  let mut app = App::new(grid(2, 3));
  for _ in 0..10 {
    app.on_key('j');
  }
  assert_eq!(app.table().selected(), 2, "cursor must not run past the last row");
}

#[test]
fn on_key_k_moves_up_and_saturates_at_zero() {
  let mut app = App::new(grid(2, 3));
  app.on_key('j');
  app.on_key('j');
  app.on_key('k');
  assert_eq!(app.table().selected(), 1);
  app.on_key('k');
  app.on_key('k');
  assert_eq!(app.table().selected(), 0, "cursor must not go negative");
}

#[test]
fn capital_g_jumps_last_and_g_jumps_first() {
  let mut app = App::new(grid(2, 5));
  app.on_key('G');
  assert_eq!(app.table().selected(), 4);
  app.on_key('g');
  assert_eq!(app.table().selected(), 0);
}

#[test]
fn horizontal_scroll_is_bounded_to_column_count() {
  let mut app = App::new(grid(3, 2));
  assert_eq!(app.table().col_offset(), 0);
  app.on_key('l');
  assert_eq!(app.table().col_offset(), 1);
  for _ in 0..10 {
    app.on_key('l');
  }
  // Bounded to the column count: the last column stays visible, the offset
  // never reaches `cols` (== 3 here).
  assert_eq!(app.table().col_offset(), 2);
  app.on_key('h');
  assert_eq!(app.table().col_offset(), 1);
  for _ in 0..10 {
    app.on_key('h');
  }
  assert_eq!(app.table().col_offset(), 0, "column offset must not go negative");
}

#[test]
fn q_sets_quit() {
  let mut app = App::new(grid(1, 1));
  assert!(!app.should_quit());
  app.on_key('q');
  assert!(app.should_quit());
}

#[test]
fn unbound_key_is_a_noop() {
  let mut app = App::new(grid(2, 2));
  app.on_key('x');
  assert_eq!(app.table().selected(), 0);
  assert_eq!(app.table().col_offset(), 0);
  assert!(!app.should_quit());
}

#[test]
fn navigation_on_empty_result_stays_in_bounds() {
  let mut app = App::new(grid(0, 0));
  app.on_key('j');
  app.on_key('G');
  app.on_key('l');
  assert_eq!(app.table().selected(), 0);
  assert_eq!(app.table().col_offset(), 0);
  assert!(!app.should_quit());
}

// ── Schema sidebar (#14) ──────────────────────────────────────────────────

use vellum::driver::Capabilities;
use vellum::model::catalog::{Catalog, Column as CatColumn, Database, Relation, RelationKind, Schema};
use vellum::tui::app::Focus;
use vellum::tui::state::paginate::PageRequest;
use vellum::tui::state::sidebar::{RelationRef, SidebarKind};

fn cat_column(name: &str) -> CatColumn {
  CatColumn {
    name: name.into(),
    data_type: "int".into(),
    nullable: true,
    primary_key: false,
  }
}

/// A catalog: database `app`, schema `public`, tables `users(id, email)` and
/// `orders(id)`.
fn catalog() -> Catalog {
  Catalog {
    databases: vec![Database {
      name: "app".into(),
      schemas: vec![Schema {
        name: "public".into(),
        relations: vec![
          Relation {
            name: "users".into(),
            kind: RelationKind::Table,
            columns: vec![cat_column("id"), cat_column("email")],
            foreign_keys: vec![],
          },
          Relation {
            name: "orders".into(),
            kind: RelationKind::Table,
            columns: vec![cat_column("id")],
            foreign_keys: vec![],
          },
        ],
      }],
    }],
  }
}

fn caps(schemas: bool) -> Capabilities {
  Capabilities {
    explain: true,
    schemas,
    foreign_keys: true,
  }
}

#[test]
fn context_label_is_the_database_then_the_open_relation() {
  // The status-line breadcrumb: the database name until a relation is opened,
  // then `schema.relation` (#86 review feedback — status shows the context).
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  assert_eq!(app.context_label(), "app", "before opening: the database name");
  app.on_key(' '); // expand the database (schema row hidden -> relations directly)
  app.on_key('j'); // cursor onto `users`
  app.on_key('\n'); // open it
  assert_eq!(app.context_label(), "public.users", "after opening: schema.relation");
}

#[test]
fn sidebar_database_node_counts_its_relations() {
  // The db tree node renders `main (N)` gwm-style — N is its relation count.
  let app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  let nodes = app.sidebar().unwrap().visible_nodes();
  assert_eq!(nodes[0].count, Some(2), "the `app` database holds users + orders");
}

#[test]
fn schema_count_totals_the_catalog_schemas() {
  // The `[1] Schema (N)` pane-title count.
  let app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  assert_eq!(app.sidebar().unwrap().schema_count(), 1, "one schema (public)");
}

#[test]
fn page_loaded_label_counts_loaded_rows_without_a_count_query() {
  // The `[2] <table> (N)` count: rows on the current page, `+` when a probe row
  // says there is a next page. No `COUNT(*)` — the browse path never counts.
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.on_key(' ');
  app.on_key('j');
  app.on_key('\n');
  app.take_page_target();
  app.apply_page(grid(1, 51)); // page_size(50) + probe row -> more pages
  assert_eq!(
    app.page_loaded_label().as_deref(),
    Some("50+"),
    "full page + probe -> more"
  );

  let mut short = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  short.on_key(' ');
  short.on_key('j');
  short.on_key('\n');
  short.take_page_target();
  short.apply_page(grid(1, 15)); // short final page
  assert_eq!(
    short.page_loaded_label().as_deref(),
    Some("15"),
    "short page: exact, no marker"
  );
}

#[test]
fn set_fetch_error_surfaces_the_message() {
  // #85: a failed page fetch is recorded on the App so the status line can show
  // it — the session stays alive instead of the `?` ending the TUI.
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  assert_eq!(app.fetch_error(), None, "no error at rest");
  app.set_fetch_error("public.orders: driver error: boom".into());
  assert_eq!(
    app.fetch_error(),
    Some("public.orders: driver error: boom"),
    "the fetch error is surfaced"
  );
}

#[test]
fn browse_starts_focused_on_the_sidebar() {
  let app = App::browse(catalog(), caps(true), Backend::Sqlite, false);
  assert_eq!(app.focus(), Focus::Sidebar);
  assert!(app.sidebar().is_some(), "browse mode has a sidebar");
  // Collapsed: only the database row is visible.
  assert_eq!(app.sidebar().unwrap().visible_nodes().len(), 1);
}

#[test]
fn tab_toggles_focus_between_sidebar_and_table() {
  let mut app = App::browse(catalog(), caps(true), Backend::Sqlite, false);
  app.on_key('\t');
  assert_eq!(app.focus(), Focus::Table);
  app.on_key('\t');
  assert_eq!(app.focus(), Focus::Sidebar);
}

#[test]
fn tab_does_nothing_in_one_shot_mode() {
  // No sidebar to focus — `Tab` is inert, focus stays on the table.
  let mut app = App::new(grid(2, 3));
  assert_eq!(app.focus(), Focus::Table);
  app.on_key('\t');
  assert_eq!(app.focus(), Focus::Table);
}

#[test]
fn space_expands_then_collapses_a_database() {
  let mut app = App::browse(catalog(), caps(true), Backend::Sqlite, false);
  let nodes = |app: &App| app.sidebar().unwrap().visible_nodes().len();
  assert_eq!(nodes(&app), 1, "collapsed: just the database");
  app.on_key(' ');
  assert_eq!(nodes(&app), 2, "expanded: the database + its `public` schema");
  app.on_key(' ');
  assert_eq!(nodes(&app), 1, "collapsed again");
}

#[test]
fn enter_on_a_relation_emits_the_open_browse_intent() {
  // Schema level hidden (SQLite/MySQL): the database expands straight to its
  // relations, but the intent still carries the schema the browse query needs.
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.on_key(' '); // expand the database → [app, users, orders]
  app.on_key('j'); // move onto `users`
  assert!(
    app.take_browse_intent().is_none(),
    "no intent until a relation is opened"
  );
  app.on_key('\n'); // open it
  assert_eq!(
    app.take_browse_intent(),
    Some(RelationRef {
      database: "app".into(),
      schema: "public".into(),
      relation: "users".into(),
    })
  );
  assert!(app.take_browse_intent().is_none(), "intent is cleared on read");
}

#[test]
fn without_schemas_the_schema_row_is_hidden() {
  // With `schemas: false` the database expands directly to relations — no
  // schema row — so two relations + the database = three visible nodes.
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.on_key(' ');
  let labels: Vec<String> = app
    .sidebar()
    .unwrap()
    .visible_nodes()
    .iter()
    .map(|n| n.label.clone())
    .collect();
  assert_eq!(labels, ["app", "users", "orders"], "no `public` row, got {labels:?}");
}

#[test]
fn with_schemas_the_schema_row_is_shown() {
  let mut app = App::browse(catalog(), caps(true), Backend::Sqlite, false);
  app.on_key(' '); // expand database → schema row appears
  app.on_key('j'); // onto `public`
  app.on_key(' '); // expand schema → relations appear
  let labels: Vec<String> = app
    .sidebar()
    .unwrap()
    .visible_nodes()
    .iter()
    .map(|n| n.label.clone())
    .collect();
  assert_eq!(labels, ["app", "public", "users", "orders"]);
}

#[test]
fn expanding_a_relation_reveals_then_hides_its_columns() {
  // The deepest level: a relation flattens to its columns when expanded. Schema
  // row hidden so the path stays short: db → relation → columns.
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.on_key(' '); // expand db → [app, users, orders]
  app.on_key('j'); // onto `users`
  app.on_key(' '); // expand `users` → its columns appear under it

  let nodes = app.sidebar().unwrap().visible_nodes();
  let labels: Vec<&str> = nodes.iter().map(|n| n.label.as_str()).collect();
  assert_eq!(
    labels,
    ["app", "users", "id", "email", "orders"],
    "columns sit under their relation, got {labels:?}"
  );
  // The column rows carry the right kind and indent one level past the relation.
  let id = &nodes[2];
  assert_eq!(id.kind, SidebarKind::Column);
  assert_eq!(id.depth, 2, "columns indent one past a depth-1 relation");
  assert!(!id.expandable, "a column is a leaf");

  app.on_key(' '); // collapse `users` → columns vanish
  let labels: Vec<String> = app
    .sidebar()
    .unwrap()
    .visible_nodes()
    .iter()
    .map(|n| n.label.clone())
    .collect();
  assert_eq!(labels, ["app", "users", "orders"], "columns hidden again");
}

#[test]
fn sidebar_capital_g_jumps_last_and_g_jumps_first() {
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.on_key(' '); // [app, users, orders]
  app.on_key('G');
  assert_eq!(app.sidebar().unwrap().selected(), 2, "G jumps to the last node");
  app.on_key('g');
  assert_eq!(app.sidebar().unwrap().selected(), 0, "g jumps to the first node");
}

#[test]
fn enter_on_a_database_toggles_it_without_intent() {
  // Enter on a non-relation node (the database) behaves like Space: it toggles
  // expansion and emits no browse intent.
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.on_key('\n');
  assert_eq!(
    app.sidebar().unwrap().visible_nodes().len(),
    3,
    "Enter expanded the database"
  );
  assert!(app.take_browse_intent().is_none(), "a database opens nothing");
  app.on_key('\n');
  assert_eq!(
    app.sidebar().unwrap().visible_nodes().len(),
    1,
    "Enter collapsed it again"
  );
}

#[test]
fn a_view_relation_maps_to_the_view_kind() {
  // Tables and views are distinct kinds so the view can icon them apart.
  let cat = Catalog {
    databases: vec![Database {
      name: "app".into(),
      schemas: vec![Schema {
        name: "public".into(),
        relations: vec![Relation {
          name: "active_users".into(),
          kind: RelationKind::View,
          columns: vec![cat_column("id")],
          foreign_keys: vec![],
        }],
      }],
    }],
  };
  let mut app = App::browse(cat, caps(false), Backend::Sqlite, false);
  app.on_key(' '); // expand db → the view row appears
  let view = &app.sidebar().unwrap().visible_nodes()[1];
  assert_eq!(view.label, "active_users");
  assert_eq!(view.kind, SidebarKind::View, "a view maps to the View kind, not Table");
}

#[test]
fn sidebar_cursor_clamps_at_both_ends() {
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.on_key(' '); // [app, users, orders]
  for _ in 0..5 {
    app.on_key('j');
  }
  assert_eq!(
    app.sidebar().unwrap().selected(),
    2,
    "cursor must not run past the last node"
  );
  for _ in 0..5 {
    app.on_key('k');
  }
  assert_eq!(app.sidebar().unwrap().selected(), 0, "cursor must not go negative");
}

// ── Paginated browse (#15) ────────────────────────────────────────────────
//
// `apply_page(result)` stands in for the runtime fetching a page: the result
// carries up to `page_size + 1` rows (50 + 1 probe here), the App trims the
// probe off the display and updates the counter. `n`/`p` page the table pane.

#[test]
fn browse_shows_a_row_counter_once_a_page_loads() {
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  assert_eq!(app.page_counter().as_deref(), Some("no rows"), "nothing fetched yet");
  app.apply_page(grid(2, 51)); // a full page plus the probe row
  assert_eq!(app.page_counter().as_deref(), Some("rows 1-50"));
  assert_eq!(app.table().rows().len(), 50, "the probe row is trimmed off the display");
}

#[test]
fn n_requests_the_next_page_and_the_counter_advances() {
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.apply_page(grid(2, 51)); // page 0, has a next
  app.on_key('\t'); // focus the table pane — pagination lives there
  app.on_key('n');
  assert_eq!(app.take_page_request(), Some(PageRequest::Next));
  assert!(app.take_page_request().is_none(), "request cleared on read");
  app.apply_page(grid(2, 20)); // runtime fetched page 1 (a partial last page)
  assert_eq!(app.page_counter().as_deref(), Some("rows 51-70"));
}

#[test]
fn n_is_inert_on_the_last_page() {
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.apply_page(grid(2, 30)); // partial page, no probe -> no next page
  app.on_key('\t');
  app.on_key('n');
  assert!(app.take_page_request().is_none(), "no next page to request");
  assert_eq!(
    app.page_counter().as_deref(),
    Some("rows 1-30"),
    "still on the only page"
  );
}

#[test]
fn p_requests_the_previous_page() {
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.apply_page(grid(2, 51));
  app.on_key('\t');
  app.on_key('n'); // -> page 1 requested
  app.take_page_request();
  app.apply_page(grid(2, 20));
  app.on_key('p');
  assert_eq!(app.take_page_request(), Some(PageRequest::Prev));
}

#[test]
fn n_and_p_do_nothing_until_the_table_is_focused() {
  // Browse opens focused on the sidebar; `n`/`p` there must not page.
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.apply_page(grid(2, 51));
  assert_eq!(app.focus(), Focus::Sidebar);
  app.on_key('n');
  app.on_key('p');
  assert!(app.take_page_request().is_none(), "sidebar focus -> no paging");
}

#[test]
fn opening_another_relation_restarts_pagination() {
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.on_key(' '); // [app, users, orders], cursor on the database
  app.on_key('j'); // onto `users`
  app.on_key('\n'); // open `users`
  app.take_browse_intent();
  app.on_key('\t'); // focus the table pane
  app.apply_page(grid(2, 51)); // users page 0 (has a next)
  app.on_key('n'); // request users page 1
  app.take_page_request();
  app.apply_page(grid(2, 20)); // users page 1
  assert_eq!(
    app.page_counter().as_deref(),
    Some("rows 51-70"),
    "paginated into users"
  );

  // Open a different relation: pagination must restart from page 0, not inherit
  // the old offset.
  app.on_key('\t'); // back to the sidebar (cursor still on `users`)
  app.on_key('j'); // onto `orders`
  app.on_key('\n'); // open `orders`
  app.take_browse_intent();
  app.on_key('\t'); // focus the table
  app.apply_page(grid(2, 10)); // orders page 0
  assert_eq!(
    app.page_counter().as_deref(),
    Some("rows 1-10"),
    "a freshly-opened relation starts at page 0, not the previous offset"
  );
}

#[test]
fn opening_a_relation_drops_a_pending_page_request() {
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.on_key(' ');
  app.on_key('j'); // users
  app.on_key('\n');
  app.take_browse_intent();
  app.on_key('\t');
  app.apply_page(grid(2, 51));
  app.on_key('n'); // page request set but NOT consumed
  app.on_key('\t'); // back to sidebar
  app.on_key('j'); // orders
  app.on_key('\n'); // opening a relation must clear the stale request
  assert!(
    app.take_page_request().is_none(),
    "a stale page request from the previous relation is dropped"
  );
}

#[test]
fn one_shot_mode_has_no_pagination() {
  let mut app = App::new(grid(2, 3));
  assert_eq!(app.page_counter(), None, "one-shot has no paginator");
  app.on_key('n'); // unbound in one-shot — must not panic or page
  app.on_key('p');
  assert!(app.take_page_request().is_none());
  assert_eq!(app.table().rows().len(), 3, "table untouched");
}

// ── SQL editor (#16) ──────────────────────────────────────────────────────

#[test]
fn query_mode_starts_focused_on_the_editor() {
  let app = App::query();
  assert_eq!(app.focus(), Focus::Editor);
  assert!(app.editor().is_some(), "query mode has an editor");
  assert!(app.editor().unwrap().is_empty(), "the buffer starts empty");
}

#[test]
fn typing_fills_the_editor_buffer() {
  let mut app = App::query();
  for c in "select 1".chars() {
    app.on_key(c);
  }
  assert_eq!(app.editor().unwrap().text(), "select 1");
}

#[test]
fn q_is_a_literal_character_in_the_editor_not_a_quit() {
  // The global `q`-quits binding must not fire while editing text.
  let mut app = App::query();
  app.on_key('q');
  assert_eq!(app.editor().unwrap().text(), "q");
  assert!(
    !app.should_quit(),
    "`q` types a character in the editor, it does not quit"
  );
}

#[test]
fn submit_emits_a_run_query_intent_with_the_buffer_text() {
  let mut app = App::query();
  for c in "select * from users".chars() {
    app.on_key(c);
  }
  assert!(app.take_run_query().is_none(), "no run intent until submitted");
  app.submit_query(); // Ctrl-Enter
  assert_eq!(app.take_run_query().as_deref(), Some("select * from users"));
  assert!(app.take_run_query().is_none(), "intent is cleared on read");
}

#[test]
fn tab_toggles_focus_between_editor_and_table() {
  let mut app = App::query();
  app.on_key('\t');
  assert_eq!(app.focus(), Focus::Table);
  app.on_key('\t');
  assert_eq!(app.focus(), Focus::Editor);
}

#[test]
fn one_shot_and_browse_have_no_editor() {
  assert!(App::new(grid(1, 1)).editor().is_none(), "one-shot has no editor");
  assert!(
    App::browse(catalog(), caps(true), Backend::Sqlite, false)
      .editor()
      .is_none(),
    "browse has no editor"
  );
  // Submitting where there is no editor is a harmless no-op.
  let mut app = App::new(grid(1, 1));
  app.submit_query();
  assert!(app.take_run_query().is_none());
}

// ── Column sort on browse (#19) ───────────────────────────────────────────

/// A browse app with `users` already loaded onto the table, focused on it.
fn browse_with_loaded_table() -> App {
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.on_key(' '); // expand db
  app.on_key('j'); // onto `users`
  app.on_key('\n'); // open it
  app.take_browse_intent();
  app.apply_page(grid(2, 3)); // columns c0, c1 land on the table
  app.on_key('\t'); // focus the table pane
  app
}

#[test]
fn s_sorts_the_current_column_and_asks_for_a_requery() {
  let mut app = browse_with_loaded_table();
  assert!(app.sort().is_none(), "no sort until asked");
  app.on_key('s');
  assert_eq!(
    app.sort().map(|s| s.order_by_clause(Backend::Sqlite)),
    Some(r#"ORDER BY "c0" ASC"#.to_string()),
    "sorts the column under the horizontal cursor (col 0)"
  );
  assert!(app.take_requery(), "a sort change asks the runtime to re-fetch");
  assert!(!app.take_requery(), "the flag clears on read");
}

#[test]
fn s_cycles_ascending_descending_off() {
  let mut app = browse_with_loaded_table();
  app.on_key('s');
  assert_eq!(
    app.sort().unwrap().order_by_clause(Backend::Sqlite),
    r#"ORDER BY "c0" ASC"#
  );
  app.on_key('s');
  assert_eq!(
    app.sort().unwrap().order_by_clause(Backend::Sqlite),
    r#"ORDER BY "c0" DESC"#
  );
  app.on_key('s');
  assert!(app.sort().is_none(), "the third press clears the sort");
}

#[test]
fn sorting_restarts_pagination_from_page_zero() {
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.on_key(' ');
  app.on_key('j');
  app.on_key('\n');
  app.take_browse_intent();
  app.apply_page(grid(2, 51)); // a full page + probe
  app.on_key('\t');
  app.on_key('n'); // page 1
  app.take_page_request();
  app.apply_page(grid(2, 20));
  assert_eq!(app.page_counter().as_deref(), Some("rows 51-70"));
  app.on_key('s'); // sort -> must reset to page 0
  assert!(app.take_requery());
  app.apply_page(grid(2, 51)); // runtime re-fetches page 0 sorted
  assert_eq!(
    app.page_counter().as_deref(),
    Some("rows 1-50"),
    "sort restarts at page 0"
  );
}

#[test]
fn opening_a_relation_clears_the_sort() {
  let mut app = browse_with_loaded_table();
  app.on_key('s'); // sort users.c0
  assert!(app.sort().is_some());
  app.on_key('\t'); // back to sidebar
  app.on_key('j'); // onto `orders`
  app.on_key('\n'); // open it
  assert!(app.sort().is_none(), "a new relation drops the previous sort");
}

#[test]
fn one_shot_mode_ignores_sort() {
  let mut app = App::new(grid(2, 3));
  app.on_key('s'); // no paginator -> server-side sort is inert
  assert!(app.sort().is_none());
  assert!(!app.take_requery());
}

#[test]
fn opening_a_relation_drops_a_pending_requery() {
  // Mirror of the stale-page-request guard: a sort raises `requery`; opening a
  // different relation resets the sort, so the stale re-query must drop too —
  // else the runtime double-fetches on top of the new open-browse intent.
  let mut app = browse_with_loaded_table();
  app.on_key('s'); // sets sort + requery, NOT consumed
  app.on_key('\t'); // back to the sidebar
  app.on_key('j'); // onto `orders`
  app.on_key('\n'); // open it
  assert!(
    !app.take_requery(),
    "a stale re-query from the previous relation is dropped"
  );
}

// ── Browse fetch target (#83) ─────────────────────────────────────────────

#[test]
fn nothing_to_fetch_before_a_relation_is_open() {
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  assert!(app.take_page_target().is_none(), "no relation open -> nothing to fetch");
}

#[test]
fn opening_a_relation_targets_page_zero_unsorted() {
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.on_key(' ');
  app.on_key('j');
  app.on_key('\n'); // open `users`
  let target = app.take_page_target().expect("opening requests page 0");
  assert_eq!(target.relation.relation, "users");
  assert_eq!(target.relation.schema, "public");
  assert_eq!((target.limit, target.offset), (51, 0));
  assert_eq!(target.order_by, None);
  assert!(app.take_page_target().is_none(), "drained — nothing pending now");
}

#[test]
fn the_target_follows_paging_then_sorting() {
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.on_key(' ');
  app.on_key('j');
  app.on_key('\n'); // open `users`
  app.take_page_target(); // drain the open
  app.apply_page(grid(2, 51)); // page 0, has a next
  app.on_key('\t'); // focus the table
  app.on_key('n'); // page 1
  let target = app.take_page_target().expect("paging requests a fetch");
  assert_eq!(target.offset, 50, "page 1 offset");
  assert_eq!(target.order_by, None);
  app.apply_page(grid(2, 51));
  app.on_key('s'); // sort column 0
  let target = app.take_page_target().expect("sorting requests a fetch");
  assert_eq!(target.offset, 0, "sort restarts at page 0");
  assert_eq!(target.order_by.as_deref(), Some(r#"ORDER BY "c0" ASC"#));
}

#[test]
fn browse_flags_a_production_connection() {
  // A `.vellum.toml` connection marked `production` threads into the browse
  // session so the header can badge it in the warning colour (#20). An ordinary
  // browse is not flagged.
  let prod = App::browse(catalog(), caps(false), Backend::Sqlite, true);
  assert!(prod.is_production(), "a production browse is flagged");

  let dev = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  assert!(!dev.is_production(), "an ordinary browse is not production");
}

#[test]
fn non_browse_modes_are_never_production() {
  // The prod marker is a browse-connection property; one-shot and the SQL
  // console carry no connection, so neither is ever production.
  assert!(!App::new(grid(1, 1)).is_production());
  assert!(!App::query().is_production());
}

// ── Export action (#102) ──────────────────────────────────────────────────

use vellum::tui::app::ExportKind;

#[test]
fn export_keys_request_csv_and_json_from_the_table_pane() {
  // `e`/`E` on the table pane raise a pure export intent the runtime drains and
  // services — same shape as the page request / run-query intents.
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.on_key('\t'); // focus the table
  assert_eq!(app.take_export_request(), None, "no export intent at rest");
  app.on_key('e');
  assert_eq!(app.take_export_request(), Some(ExportKind::Csv), "`e` exports CSV");
  assert_eq!(app.take_export_request(), None, "draining clears the intent");
  app.on_key('E');
  assert_eq!(app.take_export_request(), Some(ExportKind::Json), "`E` exports JSON");
}

#[test]
fn export_keys_are_inert_in_one_shot_mode() {
  // One-shot renders the grid full-frame with no status line, so an export
  // there would write a file with nothing on screen to say so. The action is
  // gated to the paginated (browse) layout that can report it — the same
  // self-gating `n`/`p` and `s` already do.
  let mut app = App::new(grid(2, 3));
  app.on_key('e');
  app.on_key('E');
  assert_eq!(
    app.take_export_request(),
    None,
    "no silent export where there is no status line to report it"
  );
}

#[test]
fn export_keys_are_inert_on_the_sidebar() {
  // The sidebar navigates the schema tree; there is no displayed result to dump
  // until the table pane has focus.
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  assert_eq!(app.focus(), Focus::Sidebar);
  app.on_key('e');
  assert_eq!(app.take_export_request(), None, "no export from the sidebar");
  app.on_key('\t'); // focus the table
  app.on_key('e');
  assert_eq!(
    app.take_export_request(),
    Some(ExportKind::Csv),
    "the table pane exports"
  );
}

#[test]
fn export_keys_are_plain_text_in_the_editor() {
  // In the SQL editor every printable key is text — `e` types `e`, it does not
  // export (the same rule that keeps `q` from quitting there).
  let mut app = App::query();
  app.on_key('e');
  assert_eq!(app.take_export_request(), None, "the editor types `e`");
  assert_eq!(app.editor().expect("query mode has an editor").text(), "e");
}

#[test]
fn export_status_is_surfaced_on_the_status_line() {
  // The runtime reports the outcome (path written, or the failure) through the
  // App so the view can print it on the status line — never `println!`.
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  assert_eq!(app.export_status(), None, "no export status at rest");
  app.set_export_status("wrote public.users.csv (3 rows)".into());
  assert_eq!(app.export_status(), Some("wrote public.users.csv (3 rows)"));
}

#[test]
fn a_newer_message_replaces_the_export_status() {
  // One status channel, most recent message wins: a fetch error after an export
  // must not sit behind a stale "wrote …", and a successful page clears both.
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  app.set_export_status("wrote public.users.csv (3 rows)".into());
  app.set_fetch_error("public.orders: driver error: boom".into());
  assert_eq!(app.export_status(), None, "a fetch error supersedes the export status");
  assert_eq!(app.fetch_error(), Some("public.orders: driver error: boom"));

  app.set_export_status("wrote public.users.csv (3 rows)".into());
  app.on_key(' ');
  app.on_key('j');
  app.on_key('\n');
  app.take_page_target();
  app.apply_page(grid(2, 3));
  assert_eq!(app.export_status(), None, "a successful page clears the export status");
  assert_eq!(app.fetch_error(), None, "…and the fetch error");
}

#[test]
fn the_status_line_shows_the_newest_message() {
  // The view is dumb: it prints whatever `status_message` resolves to. Both
  // writers share the one line, and the most recent one wins — an export
  // outcome must not hide behind an older fetch error, nor the reverse.
  let mut app = App::browse(catalog(), caps(false), Backend::Sqlite, false);
  assert_eq!(app.status_message(), None, "nothing to say at rest");
  app.set_fetch_error("public.orders: driver error: boom".into());
  assert_eq!(app.status_message(), Some("public.orders: driver error: boom"));
  app.set_export_status("wrote public.users.csv (3 rows)".into());
  assert_eq!(
    app.status_message(),
    Some("wrote public.users.csv (3 rows)"),
    "the export outcome supersedes the older fetch error"
  );
}
