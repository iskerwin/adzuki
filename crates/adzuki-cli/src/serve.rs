//! `adzuki serve`: Rava, the web interface (docs/rava.md).

use std::process::ExitCode;

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_rava::{Rava, bind};

#[derive(clap::Args)]
pub struct Args {
    /// The ledger, or several to switch between.
    #[arg(required = true)]
    ledgers: Vec<String>,
    /// The port on 127.0.0.1; 0 takes a free one.
    #[arg(long, default_value_t = 5080)]
    port: u16,
    /// `en` or `zh`; the browser's language if left out.
    #[arg(long, value_parser = ["en", "zh"])]
    lang: Option<String>,
    /// The day relative periods (month-1, ...) are taken around; today (local time) if left out.
    #[arg(long)]
    today: Option<String>,
    /// End when standard input does: the desktop app holds the other end, so no server outlives it.
    #[arg(long, hide = true)]
    with_parent: bool,
}

pub fn run(args: &Args) -> ExitCode {
    let today = match args.today.as_deref() {
        None => None,
        Some(s) => match crate::report::date(s) {
            Some(d) => Some(d),
            None => {
                eprintln!("adzuki serve: --today {s} is not a date");
                return ExitCode::from(2);
            }
        },
    };
    let ledgers: Vec<String> = args.ledgers.iter().map(|l| crate::absolute(l)).collect();
    for (path, named) in ledgers.iter().zip(&args.ledgers) {
        if !std::path::Path::new(path).is_file() {
            eprintln!("adzuki serve: {named} is not a file");
            return ExitCode::from(2);
        }
    }
    let lang = args
        .lang
        .as_deref()
        .map(|l| if l == "zh" { Lang::Zh } else { Lang::En });
    // not an argument: those every program on the machine can read
    let token = std::env::var("ADZUKI_API_TOKEN").ok();
    if token.as_ref().is_some_and(|t| t.len() < 16) {
        eprintln!("adzuki serve: ADZUKI_API_TOKEN is shorter than 16 characters");
        return ExitCode::from(2);
    }
    let server = match bind(args.port) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("adzuki serve: port {}: {e}", args.port);
            return ExitCode::FAILURE;
        }
    };
    if args.with_parent {
        std::thread::spawn(|| {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            std::process::exit(0);
        });
    }
    println!("http://127.0.0.1:{}/", server.port());
    let mut rava = Rava::new(&ledgers, lang, move || today.unwrap_or_else(local_today));
    rava = rava.with_quotes(Box::new(crate::price::quotes));
    rava = rava.with_candles(Box::new(crate::price::candles));
    if let Some(t) = token {
        rava = rava.with_api_token(t);
    }
    server.run(rava);
    ExitCode::SUCCESS
}

#[derive(clap::Args)]
pub struct Mcp {
    /// The ledger.
    ledger: String,
    /// Let the agent add, change and delete entries, not only read.
    #[arg(long)]
    write: bool,
}

/// `adzuki mcp`.
pub fn mcp(args: &Mcp) -> ExitCode {
    let path = crate::absolute(&args.ledger);
    if !std::path::Path::new(&path).is_file() {
        eprintln!("adzuki mcp: {} is not a file", args.ledger);
        return ExitCode::from(2);
    }
    let rava = Rava::new(&[path], Some(Lang::En), local_today);
    let (from, to) = (std::io::stdin().lock(), std::io::stdout().lock());
    match adzuki_rava::mcp::run(&rava, args.write, from, to) {
        Ok(()) => ExitCode::SUCCESS,
        // the client is gone
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("adzuki mcp: {e}");
            ExitCode::FAILURE
        }
    }
}

#[derive(clap::Args)]
pub struct Tui {
    /// The ledger.
    ledger: String,
    /// `en` or `zh`; the ledger's `language` option, or else the terminal's language, if left out.
    #[arg(long, value_parser = ["en", "zh"])]
    lang: Option<String>,
    /// The day relative periods (month-1, ...) are taken around; today (local time) if left out.
    #[arg(long)]
    today: Option<String>,
}

/// `adzuki tui`.
pub fn tui(args: &Tui) -> ExitCode {
    let no = |why: String| {
        eprintln!("adzuki tui: {why}");
        ExitCode::from(2)
    };
    let path = crate::absolute(&args.ledger);
    if !std::path::Path::new(&path).is_file() {
        return no(format!("{} is not a file", args.ledger));
    }
    let today = match args.today.as_deref().map(crate::report::date) {
        Some(None) => return no("--today is not a date".to_owned()),
        d => d.flatten(),
    };
    let set = |k| std::env::var(k).ok().filter(|v| !v.is_empty());
    let said = set("LC_ALL")
        .or_else(|| set("LC_MESSAGES"))
        .or_else(|| set("LANG"));
    let zh = |l: &str| {
        if l.starts_with("zh") {
            Lang::Zh
        } else {
            Lang::En
        }
    };
    let rava = Rava::new(&[path], args.lang.as_deref().map(zh), move || {
        today.unwrap_or_else(local_today)
    });
    let today = today.unwrap_or_else(local_today);
    let lang = (rava.lang(0)).unwrap_or_else(|| said.as_deref().map_or(Lang::En, zh));
    match adzuki_tui::run(rava, lang, today) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("adzuki tui: {e}");
            ExitCode::FAILURE
        }
    }
}

fn local_today() -> Date {
    let d = jiff::ZonedDateTime::now().date();
    Date::new(d.year().into(), d.month().into(), d.day().into()).unwrap_or_else(Date::today_utc)
}
