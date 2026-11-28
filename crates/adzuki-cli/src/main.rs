use std::process::ExitCode;

use adzuki_core::FileId;
use adzuki_engine::{FsSource, discover};
use adzuki_syntax::{TokenKind, lex};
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
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Files { ledger } => files(&ledger),
        Command::Lex { ledger, roundtrip } => lex_ledger(&ledger, roundtrip),
    }
}

fn absolute(p: &str) -> String {
    std::path::absolute(p).map_or_else(|_| p.to_owned(), |a| a.to_string_lossy().into_owned())
}

fn files(ledger: &str) -> ExitCode {
    let d = discover(&absolute(ledger), &FsSource);
    for p in d.sorted_paths() {
        println!("{p}");
    }
    for e in &d.errors {
        eprintln!("<load>:0: {}", e.message);
    }
    if d.errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn lex_ledger(ledger: &str, roundtrip: bool) -> ExitCode {
    let d = discover(&absolute(ledger), &FsSource);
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
    if bad == 0 && lossy == 0 && d.errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
