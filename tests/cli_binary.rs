//! End-to-end tests that invoke the compiled `vellum` binary via assert_cmd.
//! These exercise the user-visible CLI surface (help, version, the one-shot
//! query mode, and the exit-code contract).
//!
//! `help_prints_subcommands` is the canary: every new flag/subcommand added to
//! `src/cli.rs` must be reflected here (see CLAUDE.md / CONTRIBUTING.md).

use assert_cmd::Command;
use predicates::prelude::*;

mod common;

#[test]
fn help_prints_subcommands() {
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.arg("--help");
  // The default surface stays flag-based (`--db <FILE>`, a positional `[SQL]`,
  // `--interactive`); `connect` is the first subcommand (#72). Assert the usage
  // line, the about blurb, each default option marker, and the subcommand. As
  // the surface grows, add each new flag/subcommand row here (this canary is the
  // gate).
  cmd
    .assert()
    .success()
    .stdout(predicate::str::contains("Usage:"))
    .stdout(predicate::str::contains("SQL client"))
    .stdout(predicate::str::contains("--db"))
    .stdout(predicate::str::contains("--interactive"))
    .stdout(predicate::str::contains("--conn"))
    .stdout(predicate::str::contains("connect"))
    .stdout(predicate::str::contains("export"));
}

#[test]
fn connect_help_shows_the_name_argument() {
  // `vellum connect <NAME>` — `--help` short-circuits before any prompt or
  // keychain access, so this is safe to run in CI. It must document the
  // connection-name positional.
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.args(["connect", "--help"]);
  cmd
    .assert()
    .success()
    .stdout(predicate::str::contains("Usage:"))
    .stdout(predicate::str::contains("NAME"));
}

#[test]
fn one_shot_query_prints_rows_and_exits_zero() {
  let db = common::seeded_db();
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd
    .arg("--db")
    .arg(db.path())
    .arg("select id, label from items order by id");
  cmd
    .assert()
    .success()
    .stdout(predicate::str::contains("alpha"))
    .stdout(predicate::str::contains("beta"))
    .stdout(predicate::str::contains("gamma"));
}

#[test]
fn one_shot_invalid_sql_exits_one() {
  // A syntactically broken query is rejected before it reaches the database;
  // the binary maps the driver error to exit code 1 (the contract `unknown_flag`
  // pins at the clap layer, here at the query layer).
  let db = common::seeded_db();
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.arg("--db").arg(db.path()).arg("selct * from items");
  cmd.assert().failure().code(1);
}

#[test]
fn one_shot_rejected_write_exits_one() {
  // The read path refuses non-SELECT statements (the write gate is a separate,
  // later phase). A `delete` must not run — it exits 1, it does not silently
  // succeed.
  let db = common::seeded_db();
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.arg("--db").arg(db.path()).arg("delete from items");
  cmd.assert().failure().code(1);
}

#[test]
fn db_without_query_launches_browse_which_needs_a_terminal() {
  // `--db` alone opens the interactive browse UI. Under assert_cmd stdout is a
  // pipe, so the up-front terminal guard refuses cleanly (exit non-zero) — it
  // must NOT block on a key read (the `ratatui::try_init` failure mode is not
  // fast on every platform; the guard is what makes this deterministic).
  let db = common::seeded_db();
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.arg("--db").arg(db.path());
  cmd
    .assert()
    .failure()
    .stderr(predicate::str::contains("needs an interactive terminal"));
}

#[test]
fn db_and_conn_conflict() {
  // `--db` opens a file directly, `--conn` a named `.vellum.toml` entry — asking
  // for both is a usage error, rejected at the clap layer with a conflict
  // message (not a silent precedence pick).
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.arg("--db").arg("some.sqlite").arg("--conn").arg("prod");
  cmd
    .assert()
    .failure()
    .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn conn_unknown_name_errors() {
  // With a `.vellum.toml` in the cwd (cwd wins over the global registry, so this
  // is deterministic regardless of the runner's home), `--conn <name>` for a
  // name that isn't declared reports it by name and points at `vellum connect` —
  // it does not fall through to the terminal / a driver connect.
  let dir = tempfile::tempdir().unwrap();
  std::fs::write(
    dir.path().join(".vellum.toml"),
    "[connections.known]\nbackend = \"sqlite\"\npath = \"./known.db\"\n",
  )
  .unwrap();

  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.current_dir(dir.path()).arg("--conn").arg("unknown");
  cmd
    .assert()
    .failure()
    .stderr(predicate::str::contains("no connection `unknown`"));
}

#[test]
fn conn_with_a_query_is_refused_for_now() {
  // A one-shot query against a named connection is a later phase. `--conn x
  // "SELECT …"` must fail loudly rather than silently ignore the query and open
  // the browse UI. Checked before any config load, so no `.vellum.toml` needed.
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.arg("--conn").arg("prod").arg("select 1");
  cmd
    .assert()
    .failure()
    .stderr(predicate::str::contains("isn't supported yet"));
}

#[test]
fn interactive_without_db_is_a_usage_error() {
  // `-i` with no database/query asks to open something that isn't there; it is
  // a usage error, not a silent banner with exit 0.
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.arg("--interactive");
  cmd.assert().failure();
}

#[test]
fn interactive_refuses_without_a_terminal_before_touching_the_db() {
  // `-i` must hit the terminal guard up front — not open the database and run
  // the query first. A non-existent path proves the order: a guard *before* the
  // open yields the terminal error, a guard *after* would yield a driver error.
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd
    .arg("--db")
    .arg("/nonexistent/vellum-does-not-exist.sqlite")
    .arg("select 1")
    .arg("-i");
  cmd
    .assert()
    .failure()
    .stderr(predicate::str::contains("needs an interactive terminal"));
}

/// Seed a one-row `items` table at `path` for the DSN-encoding tests.
fn seed_items(path: &std::path::Path) {
  common::seed_sql(
    path,
    &[
      "create table items (id integer, label text)",
      "insert into items (id, label) values (1, 'alpha')",
    ],
  );
}

#[test]
fn one_shot_opens_db_path_with_percent_and_hash() {
  // `%` (percent-decode) and `#` (fragment) are URL-structural for sqlx but
  // valid in filenames on every platform. The file the user named must open,
  // not a DSN-parsed variant. Pins `cli::sqlite_dsn`'s encoding cross-platform.
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("weird%name#1.sqlite");
  seed_items(&path);
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.arg("--db").arg(&path).arg("select label from items order by id");
  cmd.assert().success().stdout(predicate::str::contains("alpha"));
}

// `?` is a valid filename byte on Unix but forbidden on Windows, so the
// query-separator case (the worst DSN mis-parse) is exercised only where such a
// file can exist.
#[cfg(unix)]
#[test]
fn one_shot_opens_db_path_with_question_mark() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("we?rd.sqlite");
  seed_items(&path);
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.arg("--db").arg(&path).arg("select label from items order by id");
  cmd.assert().success().stdout(predicate::str::contains("alpha"));
}

#[test]
fn one_shot_escapes_tabs_and_newlines_in_cells() {
  // A TEXT cell containing a tab + newline must not break the TSV row/column
  // structure: it is escaped (`\t`, `\n`) on one line, not split across lines.
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("escape.sqlite");
  common::seed_sql(
    &path,
    &["create table t (v text)", "insert into t (v) values ('a\tb\nc')"],
  );
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.arg("--db").arg(&path).arg("select v from t");
  cmd
    .assert()
    .success()
    // The literal escaped form appears; the raw tab/newline does not split it.
    .stdout(predicate::str::contains("a\\tb\\nc"));
}

#[test]
fn export_help_shows_its_options() {
  // `vellum export --help` short-circuits before any DB/keyring access, so it is
  // CI-safe. It documents the source (`--db` / `--conn`), the query, the format,
  // and the output target.
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.args(["export", "--help"]);
  cmd
    .assert()
    .success()
    .stdout(predicate::str::contains("--db"))
    .stdout(predicate::str::contains("--conn"))
    .stdout(predicate::str::contains("--query"))
    .stdout(predicate::str::contains("--format"))
    .stdout(predicate::str::contains("--table"))
    .stdout(predicate::str::contains("--output"));
}

#[test]
fn export_csv_writes_the_expected_file() {
  // The #17 acceptance CLI case: `vellum export --db … --query … --format csv
  // --output <file>` writes the CSV to the file and exits 0. Read it back and
  // assert the exact contents (header + rows, no quoting needed here).
  let db = common::seeded_db();
  let out = tempfile::NamedTempFile::new().unwrap();
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.args(["export", "--db"]);
  cmd.arg(db.path());
  cmd.args([
    "--query",
    "select id, label from items order by id",
    "--format",
    "csv",
    "--output",
  ]);
  cmd.arg(out.path());
  cmd.assert().success();

  let written = std::fs::read_to_string(out.path()).unwrap();
  assert_eq!(written, "id,label\n1,alpha\n2,beta\n3,gamma\n");
}

#[test]
fn export_json_to_stdout() {
  // No `--output` → the export goes to stdout (pipe-friendly, the scriptable
  // path). JSON is the array-of-objects shape.
  let db = common::seeded_db();
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.args(["export", "--db"]);
  cmd.arg(db.path());
  cmd.args(["--query", "select id, label from items order by id", "--format", "json"]);
  cmd.assert().success().stdout(predicate::str::contains(
    r#"[{"id":1,"label":"alpha"},{"id":2,"label":"beta"},{"id":3,"label":"gamma"}]"#,
  ));
}

#[test]
fn export_defaults_to_csv() {
  // `--format` omitted defaults to CSV (the LazySQL-parity default).
  let db = common::seeded_db();
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.args(["export", "--db"]);
  cmd.arg(db.path());
  cmd.args(["--query", "select id, label from items order by id"]);
  cmd
    .assert()
    .success()
    .stdout(predicate::str::contains("id,label"))
    .stdout(predicate::str::contains("1,alpha"));
}

#[test]
fn export_without_a_source_errors() {
  // Neither `--db` nor `--conn` is a usage error, reported clearly (not a
  // silent empty export).
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.args(["export", "--query", "select 1"]);
  cmd
    .assert()
    .failure()
    .stderr(predicate::str::contains("--db").or(predicate::str::contains("--conn")));
}

#[test]
fn export_sql_writes_insert_statements() {
  // `--format sql --table <name>` emits one dialect-correct INSERT per row.
  // `--db` is SQLite, so identifiers use ANSI double quotes.
  let db = common::seeded_db();
  let out = tempfile::NamedTempFile::new().unwrap();
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.args(["export", "--db"]);
  cmd.arg(db.path());
  cmd.args([
    "--query",
    "select id, label from items order by id",
    "--format",
    "sql",
    "--table",
    "items",
    "--output",
  ]);
  cmd.arg(out.path());
  cmd.assert().success();

  let written = std::fs::read_to_string(out.path()).unwrap();
  assert_eq!(
    written,
    "INSERT INTO \"items\" (\"id\", \"label\") VALUES (1, 'alpha');\n\
     INSERT INTO \"items\" (\"id\", \"label\") VALUES (2, 'beta');\n\
     INSERT INTO \"items\" (\"id\", \"label\") VALUES (3, 'gamma');\n"
  );
}

#[test]
fn export_sql_requires_a_table() {
  // `--format sql` needs a target table — the INSERTs are meaningless without
  // one. clap enforces it, so the run fails with a message naming `--table`.
  let db = common::seeded_db();
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.args(["export", "--db"]);
  cmd.arg(db.path());
  cmd.args(["--query", "select id from items", "--format", "sql"]);
  cmd.assert().failure().stderr(predicate::str::contains("--table"));
}

#[test]
fn export_refuses_to_overwrite_the_source_db() {
  // `--output` pointing at the source `--db` file would truncate the database
  // after the read-only query — the RO driver guards the connection, not a
  // stray filesystem write. It must refuse and leave the DB byte-for-byte
  // intact.
  let db = common::seeded_db();
  let before = std::fs::read(db.path()).unwrap();
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.args(["export", "--db"]);
  cmd.arg(db.path());
  cmd.args(["--query", "select * from items", "--format", "csv", "--output"]);
  cmd.arg(db.path());
  cmd
    .assert()
    .failure()
    .stderr(predicate::str::contains("source database"));
  assert_eq!(
    std::fs::read(db.path()).unwrap(),
    before,
    "the source DB must be untouched"
  );
}

#[test]
fn export_conn_dsn_refuses_to_overwrite_the_dsn_source() {
  // A SQLite `--conn` driven by a `VELLUM_DSN_<NAME>` override reads the DSN's
  // file, not `connection.path`. The overwrite guard must resolve the real
  // source from the DSN — `-o <that file>` still refuses and leaves it intact.
  let dir = tempfile::tempdir().unwrap();
  let db_path = dir.path().join("data.sqlite");
  common::seed_sql(
    &db_path,
    &["create table items (id integer)", "insert into items (id) values (1)"],
  );
  std::fs::write(
    dir.path().join(".vellum.toml"),
    "[connections.local]\nbackend = \"sqlite\"\npath = \"./unused.sqlite\"\n",
  )
  .unwrap();
  let before = std::fs::read(&db_path).unwrap();

  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd
    .current_dir(dir.path())
    .env("VELLUM_DSN_LOCAL", format!("sqlite:{}", db_path.display()))
    .args([
      "export",
      "--conn",
      "local",
      "--query",
      "select * from items",
      "--format",
      "csv",
      "--output",
    ]);
  cmd.arg(&db_path);
  cmd
    .assert()
    .failure()
    .stderr(predicate::str::contains("source database"));
  assert_eq!(
    std::fs::read(&db_path).unwrap(),
    before,
    "the DSN source DB must be untouched"
  );
}

#[test]
fn export_rejected_write_exits_one() {
  // Export runs through the same read-only `driver.query`, so a non-SELECT is
  // refused here too — export is not a bypass around the read gate.
  let db = common::seeded_db();
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.args(["export", "--db"]);
  cmd.arg(db.path());
  cmd.args(["--query", "delete from items", "--format", "csv"]);
  cmd.assert().failure().code(1);
}

#[test]
fn version_prints_semver() {
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.arg("--version");
  cmd
    .assert()
    .success()
    .stdout(predicate::str::contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn unknown_flag_exits_nonzero() {
  // The exit-code contract: an unrecognised flag must fail (clap exits 2, so
  // assert `.failure()` rather than a specific code). Pins the spine that the
  // one-shot mode (Phase 0) will build its `exit 0 / exit 1` contract on.
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.arg("--definitely-not-a-real-flag");
  cmd.assert().failure();
}

#[test]
fn no_args_prints_banner_and_exits_zero() {
  // No `--db`/query and not interactive: the binary prints a usage banner and
  // exits 0 (the `(None, None)` branch of `cli::run`), not an error.
  let mut cmd = Command::cargo_bin("vellum").unwrap();
  cmd.assert().success().stdout(predicate::str::contains("--db"));
}

// A closed stdout (the reader hangs up, e.g. `vellum … | head`) must not crash
// the binary. On Unix, Rust ignores SIGPIPE, so the write returns `BrokenPipe`
// and `print_result` swallows it for a clean exit — this pins that it is exit
// 0, never a 101 panic. Windows pipe/SIGPIPE semantics differ, so it is
// Unix-only.
#[cfg(unix)]
#[test]
fn one_shot_survives_a_closed_stdout_pipe() {
  use std::io::Read as _;
  use std::process::{Command as Proc, Stdio};

  // A result far larger than the OS pipe buffer (~64 KiB) so the child is
  // guaranteed to be mid-write when we drop the read end.
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("big.sqlite");
  common::seed_sql(
    &path,
    &[
      "create table t (n integer)",
      "with recursive c(n) as (select 1 union all select n + 1 from c where n < 50000) \
       insert into t (n) select n from c",
    ],
  );

  let mut child = Proc::new(env!("CARGO_BIN_EXE_vellum"))
    .arg("--db")
    .arg(&path)
    .arg("select n from t")
    .stdout(Stdio::piped())
    .spawn()
    .expect("spawn vellum");

  // Read a little, then drop stdout — closing the pipe under the child's feet.
  let mut stdout = child.stdout.take().unwrap();
  let mut buf = [0u8; 16];
  let _ = stdout.read(&mut buf);
  drop(stdout);

  let status = child.wait().expect("wait for vellum");
  assert!(
    status.success(),
    "a closed stdout must exit cleanly, not crash: {status:?}"
  );
}
