mod add;
mod check;
mod convert;
mod doctor;
mod documents;
mod dump;
mod export;
mod history;
mod import;
mod lint;
mod output;
mod plan;
mod price;
mod query;
mod reconcile;
mod report;
mod serve;

use std::io::Write;
use std::process::ExitCode;

use adzuki_core::FileId;
use adzuki_engine::{FsSource, Stage, load, load_parsed};
use adzuki_syntax::{TokenKind, lex, python_value};
use clap::{Parser, Subcommand};

/// A Beancount engine.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List every file a ledger loads, sorted (Python's `options["include"]`).
    Files { ledger: String },
    /// Lex every file of a ledger and report tokens that are not valid Beancount.
    Lex {
        ledger: String,
        /// Also check that the tokens reproduce each file byte for byte.
        #[arg(long)]
        roundtrip: bool,
    },
    /// Load the ledger fully and report its errors: where each is, what it means, how to fix it.
    Check {
        ledger: String,
        /// `text` (with the source line and fixes), `beancount` (bean-check's lines) or `json`.
        #[arg(long, default_value = "text", value_parser = ["text", "beancount", "json"])]
        format: String,
        /// `en` or `zh`; default from `LANG`.
        #[arg(long, value_parser = ["en", "zh"])]
        lang: Option<String>,
        /// Apply the safe fixes (declare what the ledger lacks: an `open`, a `commodity`), then check again.
        #[arg(long)]
        fix: bool,
    },
    /// Write the ledger as canonical JSON (docs/dump-format.md), to diff
    /// against `oracle/dump.py`.
    Dump {
        ledger: String,
        /// How far to load: `parse`, `book` (then booking) or `full`
        /// (then plugins and validation, as `loader.load_file`).
        #[arg(long, default_value = "full", value_parser = ["parse", "book", "full"])]
        stage: String,
        /// The file to write, which must not exist yet (stdout without one).
        #[arg(short, long)]
        output: Option<std::path::PathBuf>,
    },
    /// Format every file a ledger loads in place (whitespace only), or check that they are formatted.
    Format {
        ledger: String,
        /// Change nothing; list the files that would change and fail if there are any.
        #[arg(long)]
        check: bool,
        /// Only this file of the ledger, printed to stdout.
        #[arg(long)]
        stdout: bool,
        /// The column of an amount's last digit.
        #[arg(long, default_value_t = 59)]
        amount_column: usize,
    },
    /// Write a transaction where it belongs (in date order), after checking that it adds no error.
    Add {
        ledger: String,
        /// YYYY-MM-DD; today (local time) if left out.
        #[arg(long)]
        date: Option<String>,
        #[arg(long)]
        payee: Option<String>,
        #[arg(long)]
        narration: String,
        #[arg(long, default_value_t = '*')]
        flag: char,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long = "link")]
        links: Vec<String>,
        /// `ACCOUNT [NUMBER CURRENCY [COST AND PRICE]]`, once per posting.
        #[arg(long = "posting", required = true)]
        postings: Vec<String>,
        /// The file to write to, relative to the main file; `{year}` is the transaction's year. Default: the main file.
        #[arg(long)]
        file: Option<String>,
        /// Print what would be written; write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Write even if the transaction adds errors.
        #[arg(long)]
        force: bool,
        #[arg(long, default_value_t = 59)]
        amount_column: usize,
    },
    /// Explain a ledger: an entry's balances, linked entries, missing opens, options, a formatting round trip.
    #[command(subcommand)]
    Doctor(doctor::Doctor),
    /// What is still to come: recurring transactions, forecasts and goals (docs/planning.md).
    #[command(subcommand)]
    Plan(plan::Plan),
    /// How the ledger came to be, read from the git repository it is in (docs/planning.md).
    #[command(subcommand)]
    History(history::History),
    /// What the ledger's documents say: their text, searched, and the entry each belongs to (docs/planning.md).
    #[command(subcommand)]
    Documents(documents::Documents),
    /// The ledger in one zip file: every file it reads, its documents and its import configuration.
    Backup(history::Backup),
    /// Fetch the prices the ledger's commodities need, from the sources their `price` metadata names.
    Price(price::Args),
    /// Statements to entries, with the ledger's duplicates marked.
    Import(import::Args),
    /// A statement's balance against the ledger's, the assertion that records it, and what either side lacks.
    Reconcile(reconcile::Args),
    /// Print one file's tokens in the format of `oracle/lex.py`, to diff against Python.
    Tokens { file: String },
    /// Query a ledger with BQL.
    Query {
        /// The ledger to query.
        ledger: Option<String>,
        /// A BQL query.
        query: Option<String>,
        /// Print the catalog (tables, functions, operators) as JSON, in the shape of `oracle/query_catalog.py`.
        #[arg(long)]
        catalog: bool,
        /// Run each line of this file as a query and print typed results as JSON lines, in the shape of
        /// `oracle/query_dump.py`.
        #[arg(long)]
        dump: Option<String>,
        /// How to write a result (docs/query-formats.md); a PRINT always prints entries.
        #[arg(long, value_enum, default_value = "text")]
        format: query::Format,
        /// The file to write, which must not exist yet; needed for xlsx.
        #[arg(long)]
        output: Option<std::path::PathBuf>,
    },
    /// A report over a ledger (docs/reports.md).
    Report(report::Report),
    /// Check a ledger against the rules beyond Beancount's validation that it turns on (docs/lint.md).
    Lint(lint::Lint),
    /// Make a plain Beancount copy of a ledger that has adzuki's extensions (docs/extensions.md)
    Export(export::Args),
    /// Make a Beancount ledger from an hledger or ledger journal (docs/convert.md).
    Convert(convert::Args),
    /// Rava, the web interface, on this machine only (docs/rava.md).
    Serve(serve::Args),
    /// The ledger in the terminal: reports, accounts, journal, queries, and entries added and changed (docs/terminal.md)
    Tui(serve::Tui),
    /// The ledger as tools for an agent, over MCP on stdin and stdout; read only unless told otherwise (docs/api.md)
    Mcp(serve::Mcp),
    /// The language server, on stdin and stdout (docs/editor.md).
    Lsp,
}

/// `adzuki … | head` ends quietly when the reader has enough: `println!` can only panic then.
fn end_with_the_reader() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        let said = p.payload().downcast_ref::<String>();
        if said.is_some_and(|s| s.starts_with("failed printing to stdout: Broken pipe")) {
            // what the shell gives a program that SIGPIPE ended
            std::process::exit(141);
        }
        before(p);
    }));
}

fn main() -> ExitCode {
    end_with_the_reader();
    adzuki_plugins::register();
    match Cli::parse().command {
        Command::Files { ledger } => files(&ledger),
        Command::Check {
            ledger,
            format,
            lang,
            fix,
        } => check::run(&ledger, &format, lang.as_deref(), fix),
        Command::Lex { ledger, roundtrip } => lex_ledger(&ledger, roundtrip),
        Command::Dump {
            ledger,
            stage,
            output,
        } => dump_ledger(&ledger, &stage, output.as_deref()),
        Command::Tokens { file } => tokens(&file),
        Command::Report(r) => report::run(&r),
        Command::Lint(l) => lint::run(&l),
        Command::Export(a) => export::run(&a),
        Command::Convert(a) => convert::run(&a),
        Command::Serve(a) => serve::run(&a),
        Command::Tui(a) => serve::tui(&a),
        Command::Mcp(a) => serve::mcp(&a),
        Command::Lsp => match adzuki_lsp::run(FsSource) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("adzuki lsp: {e}");
                ExitCode::FAILURE
            }
        },
        Command::Doctor(d) => doctor::run(d),
        Command::Plan(p) => plan::run(p),
        Command::Documents(d) => documents::run(d),
        Command::History(h) => history::run(h),
        Command::Backup(b) => history::backup(&b),
        Command::Price(a) => price::run(a),
        Command::Import(a) => import::run(a),
        Command::Reconcile(a) => reconcile::run(a),
        Command::Add {
            ledger,
            date,
            payee,
            narration,
            flag,
            tags,
            links,
            postings,
            file,
            dry_run,
            force,
            amount_column,
        } => add::run(add::Args {
            ledger,
            date,
            payee,
            narration,
            flag,
            tags,
            links,
            postings,
            file,
            dry_run,
            force,
            style: adzuki_edit::Style { amount_column },
        }),
        Command::Format {
            ledger,
            check,
            stdout,
            amount_column,
        } => format(&ledger, check, stdout, adzuki_edit::Style { amount_column }),
        Command::Query {
            ledger,
            query: q,
            catalog,
            dump,
            format,
            output,
        } => query::run(
            ledger.as_deref(),
            q.as_deref(),
            catalog,
            dump.as_deref(),
            format,
            output.as_deref(),
        ),
    }
}

/// The ledger, loaded fully, when every file it names was read; else each file or pattern it couldn't read, on
/// stderr, after `command`. A report from part of a ledger would print totals that look right but are short.
pub(crate) fn load_whole(ledger: &str, command: &str) -> Option<adzuki_engine::Parsed> {
    let parsed = load(&absolute(ledger), &FsSource, Stage::Full);
    if parsed.unread.is_empty() {
        return Some(parsed);
    }
    for path in &parsed.unread {
        eprintln!("{command}: not read: {path}");
    }
    eprintln!("{command}: the ledger wasn't read in full, so nothing is reported");
    None
}

fn absolute(p: &str) -> String {
    std::path::absolute(p).map_or_else(|_| p.to_owned(), |a| a.to_string_lossy().into_owned())
}

fn files(ledger: &str) -> ExitCode {
    let d = load_parsed(&absolute(ledger), &FsSource);
    for p in d.sorted_paths() {
        println!("{p}");
    }
    for e in &d.errors {
        if e.kind == adzuki_core::data::ErrorKind::LoadError {
            eprintln!("<load>:0: {}", e.message);
        }
    }
    if !d
        .errors
        .iter()
        .any(|e| e.kind == adzuki_core::data::ErrorKind::LoadError)
    {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn lex_ledger(ledger: &str, roundtrip: bool) -> ExitCode {
    let d = load_parsed(&absolute(ledger), &FsSource);
    let (mut tokens, mut bad, mut lossy) = (0usize, 0usize, 0usize);
    for f in &d.files {
        let toks = lex(FileId(0), &f.text);
        tokens += toks.len();
        let lines = adzuki_core::LineIndex::new(&f.text);
        for t in toks.iter().filter(|t| t.kind == TokenKind::Error) {
            bad += 1;
            eprintln!(
                "{}:{}: not a token: {:?}",
                f.path,
                lines.line(t.span.start as usize),
                t.text(&f.text)
            );
        }
        if roundtrip && toks.iter().map(|t| t.text(&f.text)).collect::<String>() != *f.text {
            lossy += 1;
            eprintln!("{}: tokens do not reproduce the file", f.path);
        }
    }
    println!(
        "{} files, {tokens} tokens, {bad} errors{}",
        d.files.len(),
        if roundtrip {
            format!(", {lossy} lossy")
        } else {
            String::new()
        }
    );
    let load_errors = d
        .errors
        .iter()
        .any(|e| e.kind == adzuki_core::data::ErrorKind::LoadError);
    if bad == 0 && lossy == 0 && !load_errors {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn stage_of(name: &str) -> Stage {
    match name {
        "parse" => Stage::Parse,
        "book" => Stage::Book,
        _ => Stage::Full,
    }
}

fn dump_ledger(ledger: &str, stage: &str, output: Option<&std::path::Path>) -> ExitCode {
    let root = adzuki_core::path::normalize(&absolute(ledger));
    let parsed = load(&root, &FsSource, stage_of(stage));
    let value = dump::Dumper::new(&root).dump(&parsed, stage);
    let text = match serde_json::to_string_pretty(&value) {
        Ok(t) => t + "\n",
        Err(e) => {
            eprintln!("dump: {e}");
            return ExitCode::FAILURE;
        }
    };
    let written = match output {
        Some(p) => output::publish(p, text.as_bytes()),
        None => std::io::stdout().lock().write_all(text.as_bytes()),
    };
    match written {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("dump: {e}");
            ExitCode::FAILURE
        }
    }
}

fn format(ledger: &str, check: bool, stdout: bool, style: adzuki_edit::Style) -> ExitCode {
    let root = adzuki_core::path::normalize(&absolute(ledger));
    let paths: Vec<String> = if stdout {
        vec![root]
    } else {
        load_parsed(&root, &FsSource)
            .sorted_paths()
            .into_iter()
            .map(str::to_owned)
            .collect()
    };
    let mut changed = 0;
    for path in &paths {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("{path}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let formatted = adzuki_edit::format(&text, style);
        if stdout {
            print!("{formatted}");
            continue;
        }
        if formatted == text {
            continue;
        }
        changed += 1;
        if check {
            println!("{path}");
        } else if let Err(e) = std::fs::write(path, formatted) {
            eprintln!("{path}: {e}");
            return ExitCode::FAILURE;
        }
    }
    if check && changed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn tokens(file: &str) -> ExitCode {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{file}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let lines = adzuki_core::LineIndex::new(&text);
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for t in lex(FileId(0), &text)
        .into_iter()
        .filter(|t| !t.kind.is_trivia())
    {
        let start = t.span.start as usize;
        // Beancount reports the line a token ends on (an EOL's is the next).
        let line = lines.line(start) + t.text(&text).matches('\n').count() as u32;
        let row = serde_json::json!([
            t.kind.python_name(),
            line,
            t.text(&text),
            python_value(t.kind, t.text(&text))
        ]);
        if writeln!(out, "{row}").is_err() {
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
