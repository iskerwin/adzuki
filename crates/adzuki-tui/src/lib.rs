//! The ledger in the terminal (`adzuki tui`, docs/terminal.md): Rava's pages without their HTML, and the entries added,
//! changed and deleted through the API's own operations. Nothing is computed here.

pub mod app;
pub mod draw;
mod input;
mod words;

use std::io::{self, IsTerminal, stdout};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_rava::Rava;
use ratatui::crossterm::cursor::Show;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind, KeyModifiers,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{Clear, ClearType};
use rustix::event::{PollFd, PollFlags, Timespec};
use signal_hook::consts::{SIGHUP, SIGTERM, SIGTSTP};

use crate::app::{App, Outside};

/// The terminal as it was, whatever ends the program.
fn restore() {
    let _ = execute!(stdout(), DisableBracketedPaste, Show);
    ratatui::restore();
}

fn take() -> io::Result<ratatui::DefaultTerminal> {
    // `try_init` also restores it on a panic
    let t = ratatui::try_init()?;
    // not the terminal's own `clear`, which asks where the cursor is and waits for an answer
    execute!(stdout(), EnableBracketedPaste, Clear(ClearType::All))?;
    Ok(t)
}

/// Whether nobody seems to be at the other end of the terminal: there is something to read, and nothing in it.
fn gone() -> bool {
    let stdin = io::stdin();
    let mut fds = [PollFd::new(&stdin, PollFlags::IN)];
    let ready = rustix::event::poll(&mut fds, Some(&Timespec::default()));
    let empty = rustix::io::ioctl_fionread(&stdin).map_or(true, |n| n == 0);
    ready.is_ok_and(|n| n > 0) && empty
}

pub fn run(rava: Rava, lang: Lang, today: Date) -> io::Result<()> {
    if !io::stdin().is_terminal() || !stdout().is_terminal() {
        return Err(io::Error::other(
            "this needs a terminal: `adzuki report` and `adzuki query` don't",
        ));
    }
    let end = Arc::new(AtomicBool::new(false));
    for s in [SIGTERM, SIGHUP] {
        signal_hook::flag::register(s, Arc::clone(&end))?;
    }
    // reading from a terminal that is gone never comes back, so another thread sees to it
    let ending = Arc::clone(&end);
    std::thread::spawn(move || {
        // more than once, as a key can be taken between the two questions
        let (mut left, mut lost) = (4, 0);
        while left > 0 && lost < 4 {
            std::thread::sleep(Duration::from_millis(250));
            left -= i32::from(ending.load(Ordering::Relaxed));
            lost = if gone() { lost + 1 } else { 0 };
        }
        std::process::exit(1);
    });
    // before the terminal is taken: the first load can say what is wrong with it
    let mut app = App::new(rava, lang, today, (80, 24));
    let done = take().and_then(|mut t| turn(&mut app, &mut t, &end));
    restore();
    done
}

fn turn(
    app: &mut App,
    terminal: &mut ratatui::DefaultTerminal,
    end: &AtomicBool,
) -> io::Result<()> {
    let mut looked = Instant::now();
    let mut stale = true;
    while !app.quit && !end.load(Ordering::Relaxed) {
        if stale {
            terminal.draw(|f| draw::draw(app, f))?;
            stale = false;
        }
        if event::poll(Duration::from_millis(250))? {
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    if k.code == KeyCode::Char('z') && k.modifiers.contains(KeyModifiers::CONTROL) {
                        restore();
                        signal_hook::low_level::emulate_default_handler(SIGTSTP)?;
                        *terminal = take()?;
                    } else {
                        app.key(k);
                    }
                }
                Event::Paste(s) => app.paste(&s),
                _ => {}
            }
            stale = true;
        }
        if std::mem::take(&mut app.wrote) {
            while event::poll(Duration::ZERO)? {
                event::read()?;
            }
        }
        if let Some(Outside::Edit(file, line)) = app.outside.take() {
            restore();
            let done = edit(&file, line);
            *terminal = take()?;
            app.edited(done);
            stale = true;
        }
        if looked.elapsed() >= Duration::from_secs(1) {
            stale |= app.tick() | app.look_again();
            looked = Instant::now();
        }
    }
    Ok(())
}

/// The user's editor on a file; `EDITOR` may have arguments of its own.
fn edit(file: &Path, line: Option<usize>) -> Result<(), String> {
    let set = |k| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    let named = set("VISUAL")
        .or_else(|| set("EDITOR"))
        .unwrap_or_else(|| "vi".to_owned());
    let mut words = named.split_whitespace();
    let program = words.next().unwrap_or("vi");
    let mut c = Command::new(program);
    c.args(words);
    let name = program.rsplit('/').next().unwrap_or(program);
    match line {
        Some(n) if ["zed", "subl", "hx", "helix"].contains(&name) => {
            c.arg(format!("{}:{n}", file.display()));
        }
        Some(n) if ["code", "cursor", "codium"].contains(&name) => {
            c.arg("--goto").arg(format!("{}:{n}", file.display()));
        }
        Some(n) => {
            c.arg(format!("+{n}")).arg(file);
        }
        None => {
            c.arg(file);
        }
    }
    match c.status() {
        Ok(_) => Ok(()),
        Err(e) => Err(format!("{named}: {e}")),
    }
}
