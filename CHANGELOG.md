# Changelog

All notable changes to `vellum` are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> This file is the **in-progress index**. When a release is cut, the
> `## [Unreleased]` entries are moved into a per-version file under
> `changelogs/<version>.md` (stable) or
> `changelogs/pre-releases/<version>.md` (rc/alpha/beta), and a one-line
> pointer is added under **Past releases**. The release workflows source
> their notes from the per-version file, never from this index.

## [Unreleased]

### Added

- **Phase 1 — TUI export action (#102):** `e` / `E` on the result pane dump the
  currently-displayed page to CSV / JSON, through the same pure `to_csv` /
  `to_json` core the `vellum export` CLI uses (#17). The key raises an intent
  the runtime drains — the state transition stays pure and unit-tested — and
  the file is written in the working directory, named after the open relation
  (`public.users.csv`, the schema prefix dropped on engines without a schema
  level, `result.csv` when no relation is open). Every name segment is
  sanitised to `[A-Za-z0-9._-]`, so a hostile identifier cannot carry a path
  separator out of that directory, and an **existing file is refused, never
  overwritten** — the write is an atomic `create_new`, so it also refuses a
  symlink standing where the export would go rather than following it out of
  the directory. The action is gated to the browse layout: one-shot mode
  renders the grid full-frame with no status line, and an export nothing on
  screen can report is worse than no export. The outcome (`wrote
  public.users.csv (50 rows)`, or the failure) rides the status line, which now
  resolves to the newest of the export outcome and the #85 fetch error; an
  export failure ends no more sessions than a fetch failure does. The keys are
  inert on the schema sidebar and stay plain text in the SQL editor, and the
  hint row advertises them. SQL export stays CLI-only: a dump needs a target
  table name the TUI has no way to prompt for yet.
- **Phase 1 — CSV / JSON / SQL export (#17):** a new `vellum export` subcommand
  runs one read-only query and serialises the result. `--db <FILE>` (SQLite) or
  `--conn <NAME>` (a named `.vellum.toml` connection, resolved exactly like
  browse) picks the source; `--query <SQL>` runs through the same read-only
  `driver.query` — export is not a bypass around the read gate — and
  `--format csv|json|sql` (default `csv`) with an optional `-o/--output <FILE>`
  (stdout otherwise) picks the sink. CSV quoting (commas, embedded quotes,
  newlines) is owned by the `csv` crate; `NULL` is an empty field. JSON is an
  array of row objects with column order preserved (`preserve_order`), mapping
  each cell — a non-finite float to `null` (JSON has no NaN), `Decimal` /
  timestamps to their exact text, an inline object for valid embedded JSON (a
  plain string otherwise), and a `<N bytes>` marker for blobs. **SQL** emits one
  `INSERT` per row in the *source engine's* dialect (`--table <NAME>` names the
  target): identifiers quoted per engine (ANSI `"` / MySQL backticks, incl. the
  table name), string literals escaped against injection (`'` → `''`, plus `\`
  doubling on MySQL), `NULL` / non-finite float as the bare keyword, bool as
  `1`/`0` or Postgres `TRUE`/`FALSE`, and blobs as `X'…'` / bytea `'\x…'`. The
  dialect match is exhaustive over the backend enum — a new engine won't compile
  until it is handled, so there is no silent wrong-SQL path. Schema-qualified
  targets quote each segment (`public.items` -> `"public"."items"`), Postgres
  arrays serialise as an escaped `ARRAY[...]` constructor, and a Postgres dump
  leads with `SET standard_conforming_strings = on;`. Export **refuses an
  `--output` that aliases the source database** (device+inode, catching a
  symlink/hardlink and a `VELLUM_DSN_<NAME>` SQLite source) so a read-only query
  can't truncate its own file. The pure
  `to_csv` / `to_json` / `to_sql` core takes no I/O; the CLI (and a later TUI
  action, #102) writes the file. A closed stdout pipe exits cleanly.
- **Phase 1 — connection safe-mode flags (#20):** a `[connections.<name>]`
  entry now accepts `production = true` and `read_only = true` (both default
  off). A `production` connection is badged ` PROD ` in the browse header on a
  dedicated `warning` colour role — a saturated red, distinct from the softer
  error red and the accent orange — so a live-prod session is impossible to
  mistake for a dev one. `read_only` joins the schema frozen for 1.0 now
  (bolting a field onto a frozen schema later is worse than carrying an
  inert-but-parsed one); the check that refuses a write before execution rides
  the write/diff gate (#64) — no write path exists yet, and every browse is
  already read-only by construction regardless of the flag.
- **Phase 1 — `vellum --conn <name>` browses a named connection (#95):** the
  connection manager is now wired end to end — `--conn <name>` loads
  `.vellum.toml` (discovered in the cwd first, then the global config dir via
  `dirs`), resolves the credential (a keyring password, or a full DSN from a
  `VELLUM_DSN_<NAME>` override), opens the backend read-only, and browses it
  through the same UI as `--db`. The browse runtime now drives any backend
  (`Box<dyn Driver>`), so a registered Postgres / MySQL / SQLite database
  introspects and paginates identically. The DSN is assembled from the
  connection fields with the userinfo / database / `sslmode` percent-encoded
  (`percent-encoding`), so a URL-structural byte in a password can't re-parse
  the `user:pass@host` boundary and mis-route the connection; the built DSN is
  routed through each driver's own `connect`, so the per-engine read-only
  backstop is never duplicated, and it is kept out of every error message.
  `--conn` conflicts with `--db`; an unknown name reports itself and points at
  `vellum connect`; a query alongside `--conn` is refused (that path is a later
  phase). This closes the Phase-1 exit gate: connect to a registered database,
  introspect it, and browse.
- **Phase 1 — OS keyring backend + `vellum connect` (#72):** a connection's
  password can now live in the system keychain instead of a `VELLUM_DSN_*`
  environment variable. `vellum connect <name>` prompts for the password with
  no terminal echo and stores it under `vellum:<name>`, behind the existing
  `SecretStore` port — so a secret still never touches `.vellum.toml`. The
  `KeyringStore` adapter selects the native backend per OS (macOS Keychain,
  Windows Credential Manager, Linux `keyutils`); the storing seam is covered
  through the port with the in-process store (CI never touches a real
  keychain). The `<name>` is stored as given — validating it against a
  `.vellum.toml` entry lands with the connection wiring that reads the config.
- **Phase 1 — schema tree icons + connector guides (#89):** the browse sidebar
  renders like gwm's working-tree pane — a per-kind glyph on each node
  (database / schema-folder / table / view / column) preceded by tree connector
  lines (`├─` / `└─` with `│` carried down from ancestors). There are no
  `▾` / `▸` expand glyphs — a left-pinned `▶` cursor follows the highlighted row
  instead (ratatui reserves the symbol gutter on every row, so the guides stay
  aligned). Schema nodes are coloured yellow and view nodes magenta so they read
  distinctly from tables; the icon sits two spaces off the label; and the schema
  pane carries a `N of M` node counter bottom-right, mirroring the table pane.
  Requires a nerd font — the same assumption gwm makes.
- **Phase 1 — browse UI polish, gwm-style (#86):** the browse render moves to a
  `header / body / status` stack. A header line badges the database and pins a
  `vellum <version>` chip; the status line carries the key hints with the page
  range (`rows X-Y`) pinned right. The result table is now titled with the open
  relation's name (not the literal "vellum"), shows a descending sort in its
  top-right corner and a `N of N` cursor counter bottom-right, and renders the
  page query on its own line above the grid. The sidebar is a fixed, narrower
  width. The line/counter builders (`header_line`, `status_line`, `row_counter`,
  `sort_indicator`) are pure — `Line`/`String`, no backend — and unit-tested
  directly, mirroring gwm's `header_line` / `pane_counter`. The browse-only
  chrome (relation title, sort indicator, `N of N` counter) is gated so the
  one-shot `-q` view keeps its plain `vellum` title; the status line reserves the
  range's width before shrinking the hints so `rows X-Y` stays pinned at medium
  widths; and the header pads/truncates by terminal **display width** (not `char`
  count), so a CJK/emoji database name can't overflow the line and shove the
  version chip off-screen (#88). Following visual review, the chrome moved
  closer to gwm: the header badges the **engine** (`sqlite`) rather than the
  database name; the status line shows the `schema.relation` **context**
  breadcrumb instead of the (now redundant) page range; the panes carry numbered
  gwm-style titles (`[1] Schema (N)`, `[2] <relation> (<loaded>)`) with the
  loaded-row count derived without a `COUNT(*)`; the database tree node shows its
  relation count (`main (N)`) and the cursor is prefixed `▶ `; and the page query
  nests **inside** the result block above a separator rule, then the grid.
- **Phase 1 — browse runtime, the UI goes live (#83):** the browse pure-state
  (#14 sidebar, #15 pagination, #19 sort) is now **reachable and rendered**.
  `vellum --db <FILE>` (no SQL) connects SQLite, introspects the schema, and
  opens a two-pane browse UI — an indented, navigable schema sidebar and a result
  table over a status line (row counter, active sort, key hints) — fetching each
  page live as you navigate. `App` persists the open relation behind a single
  unit-tested `take_page_target()` that derives the whole fetch (relation,
  LIMIT/OFFSET, ORDER BY) from state, keeping the priority/staleness logic in the
  tested layer; the runtime stays a thin `query → apply_page`. The pure
  `page_sql` builds the read-only `SELECT * FROM "schema"."relation" [ORDER BY …]
  LIMIT n OFFSET m` (identifiers double-quoted, embedded quotes doubled), and
  `key_action` maps Enter → open-relation and Tab → focus-toggle. The terminal is
  restored on the fetch-error path. Editor/query-mode render + run, per-dialect
  identifier quoting (MySQL backticks), Postgres/MySQL browse entry, and a
  query-time error surfaced in the status line (instead of ending the session)
  are follow-ups.
- **Phase 1 — column sort on browse (#19):** a pure, ratatui-free `Sort` +
  `toggle_sort` (`tui/state/sort.rs`) — one column at a time, tri-state
  (ascending → descending → off), rendering an `ORDER BY "col" ASC|DESC` clause
  with the identifier double-quoted (embedded quotes doubled, so `a"b` can't
  break out). **Server-side by construction:** it never sorts rows in memory, so
  it stays consistent with the virtualised/paginated browse. `App` browse mode
  wires it in: `s` on the table pane toggles the sort on the column under the
  horizontal cursor, restarts pagination from page 0, and raises a re-query flag
  (`take_requery`) the runtime services by re-fetching page 0 with the new
  `ORDER BY`; opening a relation drops the sort (its columns differ). Inert
  outside browse and on an empty result. Pure clause/toggle unit-tested in
  `tests/sort_tests.rs`, the `s` wiring in `tests/tui_app_tests.rs`; splicing the
  clause into the live page query lands with the browse-runtime integration.
- **Phase 1 — SQL editor buffer (#16):** a pure, ratatui-free `EditorState`
  (`tui/state/editor.rs`) — a flat `Vec<char>` + one cursor index, with insert /
  backspace / left / right / text. A newline is just a `'\n'`, so multiline falls
  out without line bookkeeping. `App` grows a third mode, **query**
  (`App::query`): the editor over an initially-empty result table, focus starting
  on the editor and `Tab` cycling editor↔table (the focus toggle generalised so
  one-shot stays put, browse keeps sidebar↔table, query gets editor↔table). In
  the editor pane every printable key is text — `q` types `q`, it does not quit —
  and `submit_query` (Ctrl-Enter) emits a run-query intent (`take_run_query`)
  carrying the buffer, the analogue of the browse open-intent. Pure buffer
  unit-tested in `tests/editor_tests.rs`, the query-mode wiring in
  `tests/tui_app_tests.rs`; the rendered editor widget, the Esc/Ctrl-Enter key
  mapping, and running the query against the driver land with the TUI runtime
  integration.
- **Phase 1 — paginated browse cursor (#15):** a pure `Paginator`
  (`tui/state/paginate.rs`) — the LIMIT/OFFSET state for browsing a relation
  without loading it into RAM. **No `COUNT(*)`:** the cursor over-fetches by one
  (`limit() == page_size + 1`); the extra "probe" row, present iff the fetch
  returned more than a page, is how a next page is known without a total. The
  runtime reports the fetched count via `record`, which drives `has_next`, the
  `next_page`/`prev_page` bounds, and a `"rows X-Y"` / `"no rows"` counter (the
  probe row is never displayed). `App` browse mode wires it in: `apply_page`
  feeds a fetched page (trimming the probe), `n`/`p` on the table pane request
  the next/prev page (inert at the ends, on a partial last page, and in one-shot
  mode), and `page_counter()` drives the status line. Pure cursor unit-tested in
  `tests/paginate_tests.rs`, the `n`/`p` + counter wiring in
  `tests/tui_app_tests.rs`; the virtualised render and the live fetch loop land
  with the browse-runtime integration.
- **Phase 1 — schema sidebar tree (#14):** a pure, ratatui-free `SidebarState`
  (`tui/state/sidebar.rs`) over a `Catalog` — the navigation surface the browse
  view reads. The tree (`Database → Schema → Relation → Column`) is flattened to
  a list of *visible* nodes honouring expand/collapse, the cursor is a clamped
  index, and node identity is a stable index path (the catalog is introspected
  once). Backends without real schemas (`capabilities().schemas == false`:
  SQLite, MySQL) hide the schema row — relations sit directly under the database
  — but a selected relation still carries its schema name (the browse query
  needs it). `App` grows additively into two modes sharing one type: the Phase-0
  one-shot table (`App::new`, unchanged) and **browse** (`App::browse(catalog,
  capabilities)`) — a sidebar plus an initially-empty table, `Tab` toggling
  focus between the panes, and `Enter` on a relation emitting an open-browse
  intent (`take_browse_intent`) the loader (#15) consumes. State machine + focus
  + intent are unit-tested in `tests/tui_app_tests.rs`; the sidebar render and
  the live browse runtime land with #15.
- **Phase 1 — frozen `Driver` port + Postgres introspection (#11):** with three
  real impls justifying it, the port is frozen to `connect` / `query` /
  `introspect` / `backend` / `capabilities` — the contract the TUI codes against
  (`Box<dyn Driver>`, guarded by an object-safety test). `introspect()` moves
  onto the trait (all three back it), and **Postgres introspection** lands here
  (deferred from #10): `information_schema` + `pg_catalog`, **multi-schema** (a
  `Database` with every user schema), composite-safe foreign keys via
  `unnest(conkey, confkey) WITH ORDINALITY`. A new `Capabilities` record gates
  UI per backend — `explain` / `schemas` / `foreign_keys`: Postgres has real
  schemas (`schemas: true`), SQLite and MySQL collapse database and schema
  (`false`). The write path (`execute`) and streaming (`query_stream`) are
  deliberately **not** frozen onto the port — `execute`'s shape depends on the
  changeset model (#64) and streaming has no Phase-1 consumer; freezing either
  as a stub would be speculative (YAGNI). `Driver::kind()` is renamed
  `backend()`.
- **Phase 1 — MySQL driver (#11):** the third `Driver` impl, `MySqlDriver`
  (sqlx, rustls). Read-only by construction in two layers: the shared parser
  guard — now hardened to reject `SELECT … INTO OUTFILE`/`DUMPFILE`, a *file*
  write a read-only transaction does NOT stop (MySQL's guard-passing write
  vector, the analogue of Postgres's data-modifying CTE) — and a session
  `transaction_read_only = ON` set on every connection, so each autocommit
  statement runs as a READ ONLY transaction and a write (incl. a writing
  function called via `SELECT`) errors. Unlike Postgres's session option this is
  not bypassable: MySQL has no `set_config`-style function to flip it from a
  `SELECT`, and the guard refuses a bare `SET` (the PG `BEGIN` + `SET
  TRANSACTION READ ONLY` pattern does not port — MySQL errors 1568 — and `START
  TRANSACTION` is rejected by the prepared protocol, 1295). Conservative type
  mapping: int family / float·double / text family / blob family decode to their
  `Value`; `json` → `Json`; `datetime`·`timestamp`·`date`·`time` → `Timestamp`;
  the long tail (decimal, unsigned 64-bit, bit, enum/set, geometry) → an honest
  `<typename>` marker (#76). Introspection reads `information_schema` for the
  current database (`CONVERT(_ USING utf8mb4)` around its binary-collation
  columns) into the `Catalog`; MySQL's database = schema collapses to one
  `Database`/`Schema`. Integration tests run behind `it-db` against a MySQL
  service in CI (default `cargo test` stays SQLite-only).
- **Phase 1 — PostgreSQL driver (#10):** the second `Driver` impl, `PostgresDriver`
  (sqlx, rustls — `sslmode` honoured from the DSN, no OpenSSL system dep). Read-only
  by construction with **two layers**: the shared single-`SELECT` parser guard
  (now `driver::ensure_single_read_query`, parametrised by the engine dialect) and
  an explicit transaction-level `READ ONLY` around every query. The latter is the
  load-bearing boundary for PG: the parser guard passes a data-modifying CTE
  (`WITH t AS (INSERT … RETURNING *) SELECT * FROM t`, which writes), and a SELECT
  can flip the session read-only default (`set_config`) that a reused pooled
  connection inherits — but a transaction-level `READ ONLY` can't be undone by a
  single statement (the session default is kept only as defence in depth; the
  driver uses a single connection). Type mapping is conservative: bool / int2·4·8 / float4·8 / text
  family / bytea decode to their `Value`; `json`·`jsonb` → `Json`; `uuid` → `Text`;
  `timestamptz`·`timestamp`·`date`·`time` → `Timestamp`. The long tail (numeric,
  arrays, enums, …) maps to an honest non-data marker `<typename>` — never a faked
  value — with faithful decode tracked by #76. Integration tests live behind a new
  `it-db` Cargo feature (Postgres service in CI; default `cargo test` stays on
  in-memory SQLite, no Docker), seeded through a separate writable pool.
- **Phase 1 — SQLite introspection (#13):** `SqliteDriver::introspect()`
  populates the pure `Catalog` (#12) from a live SQLite database — reading
  `sqlite_master` (tables + views, internal `sqlite_*` excluded) and the
  `pragma_table_xinfo` / `pragma_foreign_key_list` table-valued functions
  (bound parameters), all on a single read transaction for a consistent
  snapshot. Columns keep ordinal order, the declared type verbatim, faithful
  nullability (`notnull == 0`, never "PK implies not-null" — a SQLite
  `PRIMARY KEY` can admit NULL), and the PK flag; generated columns are
  included. Multi-column foreign keys fold by id, and an implicit FK target
  (`references parent` with no columns) resolves to the parent's primary key.
  Internal tables are excluded by the literal `sqlite_` prefix (`GLOB`, not a
  `LIKE` whose `_` is a wildcard).
  SQLite's single schema maps to one `main` database / `main` schema. Tested
  against an in-process seeded DB (no external service). Postgres / MySQL
  introspection lands with their drivers (#10/#11), behind `it-db`.
- **Phase 1 — schema introspection model (#12):** a pure `Catalog → Database →
  Schema → Relation(table|view) → Column` tree plus `ForeignKey` — zero I/O,
  the shape `Driver::introspect()` returns and the sidebar / autocomplete / ERD
  read from. Navigation is by name at each level (`database` / `schema` /
  `relation` / `column`), insertion order is preserved (deterministic for
  diffs/tests), and `Database::resolve` follows a foreign key (same- or
  cross-schema) to its target relation. All four levels are kept even where an
  engine collapses them; the per-engine populator (#13) maps each backend onto
  the tree. Only `Catalog` is re-exported flat; nested types stay under
  `model::catalog::` (a `catalog::Column` would clash with `result::Column`).
- **Phase 1 — connection secrets core (#9):** secrets never live in
  `.vellum.toml`. A `SecretStore` port (set / get / delete a password by
  connection name) with an in-memory `MemoryStore` impl, and a `resolve` rule
  a driver consumes: a `VELLUM_DSN_<NAME>` environment override (frozen
  transform: uppercase, non-alphanumeric → `_`) wins, otherwise the stored
  password, else nothing. A present-but-unreadable override **fails closed**
  (never a silent fall-back to the store), and config load **rejects two
  connection names that collide under the override transform** so a
  `VELLUM_DSN_*` can never mis-route a secret. In-memory secrets are
  `secrecy::SecretString` — zeroized on drop and redacted in `Debug`, guarded
  by a regression test. Env precedence is tested through an injected reader (no
  `set_var` data race). The OS keyring backend and the `vellum connect` command
  that populates it are scoped to follow-up #72 (built with their consumer,
  verifiable against a real keychain — not provisionable in CI).
- **Phase 1 — `.vellum.toml` connection manager (#8):** parse the config file
  into a typed `Config` — `[connections.<name>]` (backend, host, port, user,
  database, path, sslmode) plus a `[ui]` block (`page_size` default 200,
  `theme` default "vellum"). The `backend` field resolves to the canonical
  `Backend` tag, now extended with `Postgres` / `MySql` (a variant names a
  *valid backend*, not a wired driver). The schema we freeze for 1.0 is
  deliberately strict: `deny_unknown_fields` turns a typo'd key into a hard
  error, and a plaintext `password` is **refused on presence** with a message
  pointing at the system keyring / `VELLUM_DSN_*` (secrets never live in the
  file — keyring + env resolution land in #9). Pure parse, no I/O;
  `tests/config_tests.rs` pins multi-connection parsing, `[ui]` defaults, the
  closed backend set, unknown-key rejection, and the password gate.
- **Phase 0 — one-shot CLI + TUI launch (#7):** `vellum --db <FILE> "<SQL>"`
  connects the SQLite driver, runs the read-only query, and prints the rows to
  stdout as tab-separated values (header first) — exit `0` on success, exit `1`
  on a query/driver error (invalid SQL or a refused write). Add `-i` /
  `--interactive` to render the same result in the scrollable TUI table (vim
  navigation, arrow-key aliases, `q`/`Esc` to quit) via a thin crossterm event
  loop (`tui/runtime.rs`). Shared e2e fixtures land in `tests/common/mod.rs` (a
  seeded SQLite tempfile), and `tests/cli_binary.rs` pins the one-shot
  contract: rows + exit 0, invalid SQL → exit 1, refused write → exit 1, `--db`
  without a query → usage error. The `help` canary now tracks the `--db` /
  `--interactive` surface.
- **Phase 0 — result table TUI (#6):** render a `QueryResult` as a scrollable
  ratatui table with vim navigation, split TEA-style — a pure
  `tui/state/table.rs` (row cursor + horizontal column scroll, all clamped to
  bounds), an `App` whose `on_key` is the whole input contract (`j`/`k`/`g`/`G`
  move the row cursor, `h`/`l` scroll columns, `q` quits, unknown keys no-op),
  and a thin `tui/view.rs` render (content-fit column widths, cursor highlight,
  no `println!`). Vertical scroll-into-view is delegated to ratatui's stateful
  widget keyed on the cursor. The state machine is unit-tested ratatui-free
  (`tests/tui_app_tests.rs`); the render is smoke-tested through `TestBackend`
  (`tests/tui_view_tests.rs`). The live event loop wires in with the one-shot /
  interactive mode (#7).
- **Phase 0 — SQLite driver (#5):** the `Driver` port sketch (`connect` /
  `query` / `kind`) and its first and only impl, `SqliteDriver` (sqlx, bundled
  libsqlite3, in-process — no system dependency). Maps SQLite's five storage
  classes (NULL / INTEGER / REAL / TEXT / BLOB) onto the normalised `Value`
  and reports the `Backend::Sqlite` tag. The read path is read-only by
  construction: the input is validated with `sqlparser` (one `SELECT`-style
  statement only — DML/DDL, `CREATE TEMP`, and multi-statement payloads are
  refused) and connections open `SQLITE_OPEN_READONLY` as a backstop, so a
  write through `query()` can't run — intentional writes await the gated
  write/diff path. The port stays minimal on purpose; it freezes with the
  richer capabilities/introspection in Phase 1, when Postgres / MySQL become
  the 2nd/3rd impls.
- **Phase 0 — domain model (#4):** the pure, cross-database `Value` enum
  (`Null` / `Bool` / `Int` / `Float` / `Text` / `Bytes` / `Json` / `Timestamp`)
  with a total `Value::kind() → TypeKind` mapping and a canonical `Display`,
  plus the row-oriented `QueryResult { columns, rows, affected }` container
  (`Column`, `Row`). Conservative for SQLite (no I/O); `Decimal` / `Uuid` /
  `Array` and a parsed JSON payload land with Postgres.
- **Phase 0 — binary skeleton (#3):** async entry point on a `tokio` runtime
  (`#[tokio::main]`), a typed `VellumError` surface with `Io` / `Arg` /
  `Driver` categories (`thiserror`), and the unknown-flag exit-code contract
  pinned by an e2e test. The one-shot `--db <file> "<sql>"` argument surface
  and its TUI/one-shot dispatch land with the SQLite driver (#5, #7).
- Initial project scaffold: Cargo `bin` + `lib`, 2-space rustfmt, CI
  (fmt / clippy / test matrix / hook-smoke / audit), release + pre-release
  workflows, Homebrew tap template, dependabot, issue / PR templates, opt-in
  pre-commit hook, Makefile, house rules (CLAUDE.md / AGENTS.md), and a green
  TDD harness (`tests/cli_binary.rs` canary). Pre-Phase-0.

### Changed

- **Browse TUI adopts a claude-dark theme by default + a readability pass
  (#92):** the render path now reads every colour from a role-based `Theme`
  (`src/tui/theme.rs`) instead of hard-coding ratatui base colours, and ships
  the Anthropic orange **claude-dark** palette as the default (ported from
  gwm's `claude_dark()`). The selected row — grid and sidebar — is a
  `selection_bg` surface fill rather than a harsh full-row reverse: the text
  keeps its own foreground and a single left cursor marks the row (no doubled
  `>>` over an inverted bar). The data grid reads far calmer: `NULL` renders
  muted (not like a real value), numeric columns right-align so decimals line
  up, and the header row sits on the accent (bold) so it detaches from the
  data. Focus is now an unmistakable colour diff — a focus-orange border on the
  active pane, muted on the idle one. A configurable `[theme]` block in
  `.vellum.toml` is a deliberate follow-up; this ships the default first.
- **MSRV raised to 1.88** (was 1.86): ratatui 0.30 — the Phase 0 TUI stack —
  declares rust-version 1.88, so the crate floor follows. The README badge and
  the CONTRIBUTING prerequisite are updated to match; CI enforces it via
  `clippy::incompatible_msrv` against `@stable`. (#6)

### Fixed

- **A failed browse page fetch no longer ends the session (#85):** the browse
  loop used to ride `?` straight out on a query error, restoring the terminal
  and quitting the whole TUI. The fetch is now routed through `apply_fetch` —
  on failure it records the error (`schema.relation: <driver message>`) and
  returns, so the session stays up and navigable; a later successful page
  clears it. The error rides the right of the status line, bracketed and pinned
  in red (priority floor: it clips alone before a hint is dropped, and control
  characters are collapsed so a multi-line error can't split the row). In the
  same pass the status-line hints move to gwm's keyed style (a bold key + muted
  label, two spaces between groups) instead of one flat dim run.

## Past releases

_None yet._
