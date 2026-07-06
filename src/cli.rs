//! CLI surface (clap). Phase 0 ships the one-shot mode: `vellum --db <FILE>
//! "<SQL>"` connects the SQLite `Driver`, runs the (read-only) query, and
//! prints the rows to stdout — exit 0 on success, exit 1 on a query/driver
//! error. `--interactive` renders the same result in the scrollable TUI table
//! instead (vim navigation, `q` to quit). `run` is `async` because the driver
//! layer it dispatches to is async on the tokio runtime bootstrapped in `main`.

use std::io::IsTerminal;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::config::Config;
use crate::driver::{connect_named, sqlite_dsn_path, Driver, SqliteDriver};
use crate::error::{Result, VellumError};
use crate::export;
use crate::keyring_store::{store_secret, KeyringStore};
use crate::model::{Backend, QueryResult};
use crate::secrets::{resolve, Credential, MemoryStore, SecretStore, SecretString};
use crate::tui;
use crate::tui::app::App;

#[derive(Debug, Parser)]
#[command(
  name = "vellum",
  bin_name = "vellum",
  version,
  about = "TUI SQL client — browse, query, edit databases in the terminal",
  long_about = "vellum — a terminal SQL client (browse, query, and safely edit \
databases with a GitHub-like diff). Phase 0: one-shot `--db <FILE> \"<SQL>\"` \
prints a read-only query; add `--interactive` for the scrollable TUI table."
)]
pub struct Cli {
  /// Subcommands (e.g. `connect`). When omitted, the default one-shot / browse
  /// surface (`--db`, `[SQL]`, `--interactive`) applies.
  #[command(subcommand)]
  pub command: Option<Command>,

  /// Path to the SQLite database file to open (read-only).
  #[arg(long, value_name = "FILE")]
  pub db: Option<std::path::PathBuf>,

  /// SQL query to run against `--db`. Read-only: only a single `SELECT`-style
  /// statement is accepted; writes are refused (the write gate is a later
  /// phase).
  #[arg(value_name = "SQL")]
  pub sql: Option<String>,

  /// Render the result in the scrollable TUI table (vim navigation, `q` to
  /// quit) instead of printing it to stdout.
  #[arg(short = 'i', long)]
  pub interactive: bool,

  /// Browse a named connection from `.vellum.toml` (read-only). The password is
  /// resolved from the OS keyring, or a full DSN from a `VELLUM_DSN_<NAME>`
  /// environment override. Conflicts with `--db` (that opens a SQLite file
  /// directly).
  #[arg(long, value_name = "NAME", conflicts_with = "db")]
  pub conn: Option<String>,
}

/// vellum subcommands. Phase 1 adds `connect`; the default (no subcommand)
/// surface stays the flag-based one-shot / browse mode.
#[derive(Debug, Subcommand)]
pub enum Command {
  /// Store a connection's password in the OS keyring (prompted, no echo).
  ///
  /// Reads the password interactively and stores it under `vellum:<name>` so a
  /// secret never lives in `.vellum.toml`. The `<name>` is stored as given —
  /// validating it against a `.vellum.toml` entry lands with the connection
  /// wiring that reads the config.
  Connect {
    /// The connection name to store a password for (the `[connections.<name>]`
    /// key it will resolve against).
    #[arg(value_name = "NAME")]
    name: String,
  },

  /// Export a read-only query result to CSV or JSON (writes a file, or stdout).
  ///
  /// The scriptable counterpart to browse: run one `SELECT` and serialise the
  /// rows. Source is either a `--db` SQLite file or a named `--conn` connection
  /// (same resolution as browse). Goes through the same read-only `query`, so a
  /// non-SELECT is refused here too.
  Export(ExportArgs),
}

/// Arguments for `vellum export`. Exactly one source (`--db` / `--conn`) is
/// required — clap enforces they're mutually exclusive.
#[derive(Debug, Args)]
pub struct ExportArgs {
  /// SQLite database file to query (read-only). Use instead of `--conn`.
  #[arg(long, value_name = "FILE", conflicts_with = "conn")]
  pub db: Option<std::path::PathBuf>,

  /// Named `.vellum.toml` connection to query (read-only). Use instead of `--db`.
  #[arg(long, value_name = "NAME", conflicts_with = "db")]
  pub conn: Option<String>,

  /// SQL query to run. Read-only: a single `SELECT`-style statement.
  #[arg(short = 'q', long, value_name = "SQL")]
  pub query: String,

  /// Output format.
  #[arg(long, value_enum, default_value = "csv")]
  pub format: ExportFormat,

  /// Target table for `--format sql` INSERT statements (required for `sql`).
  #[arg(long, value_name = "NAME", required_if_eq("format", "sql"))]
  pub table: Option<String>,

  /// Write to this file instead of stdout.
  #[arg(short = 'o', long, value_name = "FILE")]
  pub output: Option<std::path::PathBuf>,
}

/// The export serialisation format (`--format`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ExportFormat {
  Csv,
  Json,
  /// `INSERT` statements in the source engine's SQL dialect (needs `--table`).
  Sql,
}

/// Run the resolved CLI. Returns `Ok(())` on success; the binary maps an `Err`
/// to a non-zero exit in `main` (the one-shot `exit 0 / exit 1` contract).
pub async fn run(cli: Cli) -> Result<()> {
  // A subcommand takes the whole run; the default surface applies only when
  // none is given. `connect` is sync (prompt + keyring); `export` is async (it
  // opens a driver and runs a query).
  if let Some(command) = cli.command {
    return match command {
      Command::Connect { name } => connect(&name),
      Command::Export(args) => run_export(args).await,
    };
  }
  // `--conn <name>` browses a named `.vellum.toml` connection (read-only). It
  // conflicts with `--db` at the clap layer; a query against a named connection
  // is a later phase, so refuse a stray `[SQL]` rather than silently ignore it.
  if let Some(name) = cli.conn {
    if cli.sql.is_some() {
      return Err(VellumError::Arg(
        "a query against a named connection isn't supported yet — pass `--conn <name>` alone to browse".to_string(),
      ));
    }
    return browse_connection(&name).await;
  }
  let interactive = cli.interactive;
  match (cli.db, cli.sql) {
    (Some(db), Some(sql)) => {
      // Open by path (not a DSN string) so the literal file named is queried —
      // see `SqliteDriver::open_readonly`.
      // For `-i`, refuse a non-terminal before doing any work — no point opening
      // the database or running the query if the result can't be rendered.
      if interactive {
        require_terminal()?;
      }
      let driver = SqliteDriver::open_readonly(&db).await?;
      let result = driver.query(&sql).await?;
      if interactive {
        tui::run(result)
      } else {
        print_result(&result)
      }
    }
    // `--db` with no query opens the interactive browse UI: introspect the
    // schema, then navigate it and page through tables live (read-only).
    (Some(db), None) => {
      require_terminal()?;
      let driver = SqliteDriver::open_readonly(&db).await?;
      let catalog = driver.introspect().await?;
      // A raw `--db` file has no `.vellum.toml` entry, so it is never a flagged
      // production connection.
      let app = App::browse(catalog, driver.capabilities(), driver.backend(), false);
      tui::browse(Box::new(driver), app).await
    }
    (None, Some(_)) => Err(VellumError::Arg("--db <FILE> is required to run a query".to_string())),
    // `--interactive` without a database/query is a usage error, not a silent
    // banner: the user asked to open something that isn't there.
    (None, None) if interactive => Err(VellumError::Arg(
      "--interactive needs --db <FILE> and a query, e.g. `vellum --db data.sqlite \"select * from t\" -i`".to_string(),
    )),
    (None, None) => {
      println!(
        "vellum — pass `--db <FILE> \"<SQL>\"` to run a query (add `-i` for the TUI), \
`--db <FILE>` alone to browse the schema, or `--help` for usage."
      );
      Ok(())
    }
  }
}

/// `vellum export`: resolve the source to a read-only driver, run the query,
/// serialise the result, and write it to the `--output` file or stdout.
async fn run_export(args: ExportArgs) -> Result<()> {
  let (driver, source) = export_driver(args.db, args.conn).await?;
  // Guard the write path: `--output` aliasing the source file would truncate the
  // database once we write to it (the read-only driver protects the *connection*,
  // not a stray filesystem write). Refuse before running the query.
  if let (Some(output), Some(source)) = (args.output.as_deref(), source.as_deref()) {
    if same_file(output, source) {
      return Err(VellumError::Arg(format!(
        "refusing to write the export over the source database ({}) — choose a different --output path",
        source.display()
      )));
    }
  }
  let result = driver.query(&args.query).await?;
  let rendered = match args.format {
    ExportFormat::Csv => export::to_csv(&result)?,
    ExportFormat::Json => export::to_json(&result)?,
    ExportFormat::Sql => {
      // clap `required_if_eq` guarantees `--table` here; the fallback keeps the
      // no-`unwrap` rule if the arg wiring ever changes.
      let table = args
        .table
        .as_deref()
        .ok_or_else(|| VellumError::Arg("`--format sql` needs a target table: pass --table <NAME>".to_string()))?;
      export::to_sql(&result, table, driver.backend())?
    }
  };
  write_export(&rendered, args.output.as_deref())
}

/// Resolve an export source to a read-only driver plus the local file it reads
/// (if any), so the caller can refuse an `--output` that would clobber it: a
/// `--db` SQLite file, or a named `--conn` connection (same config + credential
/// resolution as browse). A network connection has no local file (`None`).
/// Exactly one source is required; clap already rejects passing both.
async fn export_driver(
  db: Option<std::path::PathBuf>,
  conn: Option<String>,
) -> Result<(Box<dyn Driver>, Option<std::path::PathBuf>)> {
  match (db, conn) {
    // `conn` is guaranteed `None` here (clap `conflicts_with`), so `_` is safe.
    (Some(path), _) => {
      let driver = SqliteDriver::open_readonly(&path).await?;
      Ok((Box::new(driver), Some(path)))
    }
    (None, Some(name)) => {
      let config = Config::load()?;
      let connection = config.connections.get(&name).ok_or_else(|| {
        VellumError::Arg(format!(
          "no connection `{name}` in `.vellum.toml` — run `vellum connect {name}` or add a `[connections.{name}]` entry"
        ))
      })?;
      let credential = resolve_credential(connection.backend, &name, &KeyringStore::new())?;
      // Only a SQLite connection reads a local file that `--output` could clobber.
      // A `VELLUM_DSN_<NAME>` override resolves to a `Credential::Dsn`, and the
      // real file is the DSN's — derived exactly as the driver opens it — not
      // `connection.path`.
      let source = match connection.backend {
        Backend::Sqlite => match &credential {
          Some(Credential::Dsn(dsn)) => {
            use secrecy::ExposeSecret as _;
            sqlite_dsn_path(dsn.expose_secret())
          }
          _ => connection.path.as_deref().map(std::path::PathBuf::from),
        },
        Backend::Postgres | Backend::MySql => None,
      };
      Ok((connect_named(connection, credential).await?, source))
    }
    (None, None) => Err(VellumError::Arg(
      "export needs a source: pass --db <FILE> or --conn <NAME>".to_string(),
    )),
  }
}

/// Whether two paths resolve to the same file on disk. On Unix this compares the
/// device + inode (via `metadata`, which follows symlinks), so it catches a
/// symlink *and* a hardlink to the source; elsewhere it compares canonical
/// paths. A path that doesn't exist can't alias an existing source, so a failed
/// stat is "not the same file".
#[cfg(unix)]
fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
  use std::os::unix::fs::MetadataExt as _;
  match (std::fs::metadata(a), std::fs::metadata(b)) {
    (Ok(ma), Ok(mb)) => ma.dev() == mb.dev() && ma.ino() == mb.ino(),
    _ => false,
  }
}

#[cfg(not(unix))]
fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
  match (a.canonicalize(), b.canonicalize()) {
    (Ok(ca), Ok(cb)) => ca == cb,
    _ => false,
  }
}

/// Write the rendered export to `path`, or to stdout when `None`. The file gets
/// the exact bytes; stdout gains a trailing newline only when the payload lacks
/// one (JSON), so a shell prompt doesn't butt against the last line. A closed
/// stdout (piped into `head`) is a clean exit, not a panic — same as the
/// one-shot print path.
fn write_export(rendered: &str, path: Option<&std::path::Path>) -> Result<()> {
  use std::io::Write as _;

  let Some(path) = path else {
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_all(rendered.as_bytes()) {
      return swallow_broken_pipe(e);
    }
    if !rendered.ends_with('\n') {
      if let Err(e) = out.write_all(b"\n") {
        return swallow_broken_pipe(e);
      }
    }
    return match out.flush() {
      Ok(()) => Ok(()),
      Err(e) => swallow_broken_pipe(e),
    };
  };
  Ok(std::fs::write(path, rendered)?)
}

/// `vellum --conn <name>`: load `.vellum.toml`, resolve the connection's
/// credential (a keyring password, or a full DSN from a `VELLUM_DSN_<NAME>`
/// override), open the backend read-only, and browse it.
///
/// The config load + name lookup run *before* the terminal check on purpose:
/// they are cheap, local, read-only, and a bad name should report "no such
/// connection" rather than "needs a terminal". The terminal gate then fails
/// fast — before the keyring / network — so a piped invocation never opens a
/// real connection just to bail on the render.
async fn browse_connection(name: &str) -> Result<()> {
  let config = Config::load()?;
  let connection = config.connections.get(name).ok_or_else(|| {
    VellumError::Arg(format!(
      "no connection `{name}` in `.vellum.toml` — run `vellum connect {name}` or add a `[connections.{name}]` entry"
    ))
  })?;
  require_terminal()?;
  let credential = resolve_credential(connection.backend, name, &KeyringStore::new())?;
  let driver = connect_named(connection, credential).await?;
  let catalog = driver.introspect().await?;
  let app = App::browse(catalog, driver.capabilities(), driver.backend(), connection.production);
  tui::browse(driver, app).await
}

/// Resolve a connection's credential, skipping the OS keyring for backends that
/// need no password.
///
/// SQLite opens by path and never needs a secret, so its browse must not be
/// gated by the keyring's availability: an unreachable keyring (no session
/// keyutils on a headless box, a locked keychain) surfaces as an OS error — not
/// `NoEntry` — which would otherwise fail `resolve` before `connect_named` even
/// runs. For SQLite we resolve against an empty store, so a `VELLUM_DSN_<NAME>`
/// override still applies but the keyring is never touched. Network backends do
/// need a secret, so they consult the real `keyring`.
pub fn resolve_credential(backend: Backend, name: &str, keyring: &dyn SecretStore) -> Result<Option<Credential>> {
  match backend {
    Backend::Sqlite => resolve(name, &MemoryStore::default()),
    Backend::Postgres | Backend::MySql => resolve(name, keyring),
  }
}

/// `vellum connect <name>`: read a password with no terminal echo and store it
/// in the OS keyring under the connection name. Thin wrapper — it injects the
/// two untestable edges (the `rpassword` prompt and the real [`KeyringStore`])
/// into [`connect_with`], then prints the confirmation.
fn connect(name: &str) -> Result<()> {
  connect_with(&KeyringStore::new(), name, || {
    rpassword::prompt_password(format!("Password for `{name}`: "))
      .map_err(|e| VellumError::Secret(format!("could not read the password: {e}")))
  })?;
  println!("stored the password for `{name}` in the system keyring");
  Ok(())
}

/// The core of `vellum connect`, with the password source and the secret store
/// injected so the whole path — read the password, wrap it in a
/// [`SecretString`], store it under `name` — is exercisable without a tty or a
/// real keychain. `read_password` yields the plaintext (an aborted / failed
/// prompt is an `Err`, and nothing is stored); the real command passes
/// `rpassword` + a [`KeyringStore`], tests pass a fake reader + `MemoryStore`.
pub fn connect_with(store: &dyn SecretStore, name: &str, read_password: impl FnOnce() -> Result<String>) -> Result<()> {
  let password = read_password()?;
  store_secret(store, name, &SecretString::from(password))
}

/// Refuse to launch a full-screen TUI when stdout is not a terminal (piped,
/// redirected, or a CI runner). `ratatui::try_init` does not fail fast on every
/// platform — on Windows under a pipe it can leave `event::read` blocking
/// forever — so we gate up front and fail cleanly instead of hanging.
fn require_terminal() -> Result<()> {
  if std::io::stdout().is_terminal() {
    Ok(())
  } else {
    Err(VellumError::Arg(
      "this view needs an interactive terminal; pipe a query instead, e.g. \
`vellum --db data.sqlite \"select * from t\"`"
        .to_string(),
    ))
  }
}

/// Print a query result to stdout as tab-separated rows (header first). Tabs,
/// newlines, and backslashes inside a cell are escaped so the row/column
/// structure survives arbitrary TEXT values; cells otherwise render via
/// `Value`'s `Display`. Writes through a locked handle and treats a closed
/// stdout (e.g. piped into `head`) as a clean exit rather than a panic.
fn print_result(result: &QueryResult) -> Result<()> {
  use std::io::Write as _;

  let mut out = std::io::stdout().lock();
  let header = result
    .columns
    .iter()
    .map(|c| escape_cell(&c.name))
    .collect::<Vec<_>>()
    .join("\t");
  if let Err(e) = writeln!(out, "{header}") {
    return swallow_broken_pipe(e);
  }
  for row in &result.rows {
    let line = row
      .iter()
      .map(|v| escape_cell(&v.to_string()))
      .collect::<Vec<_>>()
      .join("\t");
    if let Err(e) = writeln!(out, "{line}") {
      return swallow_broken_pipe(e);
    }
  }
  if let Err(e) = out.flush() {
    return swallow_broken_pipe(e);
  }
  Ok(())
}

/// Escape the TSV-structural characters in a cell so a tab or newline in TEXT
/// data can't break the column/row layout. Reversible: `\` → `\\` first, then
/// tab / newline / carriage return.
fn escape_cell(s: &str) -> String {
  s.replace('\\', "\\\\")
    .replace('\t', "\\t")
    .replace('\n', "\\n")
    .replace('\r', "\\r")
}

/// A closed stdout (broken pipe, e.g. piped into `head`) is a normal end, not a
/// failure: return `Ok` instead of letting the write panic (exit 101). Any other
/// I/O error propagates as `VellumError::Io`.
fn swallow_broken_pipe(e: std::io::Error) -> Result<()> {
  if e.kind() == std::io::ErrorKind::BrokenPipe {
    Ok(())
  } else {
    Err(e.into())
  }
}
