mod dump;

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
    /// Load the ledger fully and report its errors, as `bean-check` does.
    Check { ledger: String },
    /// Write the ledger as canonical JSON (docs/dump-format.md), to diff
    /// against `oracle/dump.py`.
    Dump {
        ledger: String,
        /// How far to load: `parse`, `book` (then booking) or `full`
        /// (then plugins and validation, as `loader.load_file`).
        #[arg(long, default_value = "full", value_parser = ["parse", "book", "full"])]
        stage: String,
        #[arg(short, long)]
        output: Option<std::path::PathBuf>,
    },
    /// Print one file's tokens in the format of `oracle/lex.py`, to diff against Python.
    Tokens { file: String },
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Files { ledger } => files(&ledger),
        Command::Check { ledger } => check(&ledger),
        Command::Lex { ledger, roundtrip } => lex_ledger(&ledger, roundtrip),
        Command::Dump {
            ledger,
            stage,
            output,
        } => dump_ledger(&ledger, &stage, output.as_deref()),
        Command::Tokens { file } => tokens(&file),
    }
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
        if roundtrip && toks.iter().map(|t| t.text(&f.text)).collect::<String>() != f.text {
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

fn check(ledger: &str) -> ExitCode {
    let root = adzuki_core::path::normalize(&absolute(ledger));
    let loaded = load(&root, &FsSource, Stage::Full);
    let mut out = std::io::stdout().lock();
    for e in &loaded.errors {
        let _ = writeln!(out, "{}:{}: {}\n", e.file, e.line, e.message);
    }
    if loaded.errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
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
        Some(p) => std::fs::write(p, text),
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
