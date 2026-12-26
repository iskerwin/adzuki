//! `adzuki convert`: an hledger or ledger journal as Beancount (docs/convert.md).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use adzuki_convert::{Dialect, Names, convert};

#[derive(clap::Args)]
pub struct Args {
    /// The journal; the files it includes are read too.
    journal: String,
    /// The tool the journal is written for: the same text can mean something else to the other.
    #[arg(long)]
    from: From,
    /// The Beancount file to make, which must not exist yet.
    #[arg(long)]
    to: PathBuf,
    /// What an account, with those under it, is called in Beancount.
    #[arg(long, value_name = "OLD=NEW", value_parser = pair)]
    account: Vec<(String, String)>,
    /// What a commodity is called in Beancount; `=CNY` names the one of amounts without any.
    #[arg(long, value_name = "OLD=NEW", value_parser = pair)]
    commodity: Vec<(String, String)>,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum From {
    Hledger,
    Ledger,
}

fn pair(s: &str) -> Result<(String, String), String> {
    match s.rsplit_once('=') {
        Some((a, b)) if !b.is_empty() => Ok((a.to_owned(), b.to_owned())),
        _ => Err("write it as OLD=NEW".into()),
    }
}

pub fn run(a: &Args) -> ExitCode {
    match made(a) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("adzuki convert: {why}");
            eprintln!("adzuki convert: nothing was written");
            ExitCode::FAILURE
        }
    }
}

fn made(a: &Args) -> Result<(), String> {
    let there = |to: &Path| to.symlink_metadata().is_ok();
    if there(&a.to) {
        return Err(format!("{} exists", a.to.display()));
    }
    let dialect = match a.from {
        From::Hledger => Dialect::Hledger,
        From::Ledger => Dialect::Ledger,
    };
    let names = Names {
        accounts: a.account.clone(),
        commodities: a.commodity.clone(),
    };
    let c = convert(&a.journal, dialect, &names).map_err(|e| e.to_string())?;
    let failed = |e: std::io::Error| format!("{}: {e}", a.to.display());
    if let Some(up) = a.to.parent() {
        std::fs::create_dir_all(up).map_err(failed)?;
    }
    // not over a file that came to be meanwhile
    let mut f = std::fs::File::create_new(&a.to).map_err(failed)?;
    if let Err(e) = f.write_all(c.text.as_bytes()).and_then(|()| f.sync_all()) {
        let _ = std::fs::remove_file(&a.to);
        return Err(failed(e));
    }
    for (at, what, times) in &c.told {
        let at = at.as_ref().map(|a| format!("{a}: ")).unwrap_or_default();
        let times = if *times > 1 {
            format!(" ({times} times)")
        } else {
            String::new()
        };
        eprintln!("{at}{what}{times}");
    }
    println!("{}: {} transactions", a.to.display(), c.transactions);
    Ok(())
}
