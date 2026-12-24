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
    server.run(Rava::new(&ledgers, lang, move || {
        today.unwrap_or_else(local_today)
    }));
    ExitCode::SUCCESS
}

fn local_today() -> Date {
    let d = jiff::ZonedDateTime::now().date();
    Date::new(d.year().into(), d.month().into(), d.day().into()).unwrap_or_else(Date::today_utc)
}
