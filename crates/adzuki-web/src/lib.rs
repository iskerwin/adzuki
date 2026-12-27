//! Rava in a browser: a request goes in as a line of JSON and a body, an answer comes out the same way. The files are
//! those of the WASI host, which `web/wasi.js` keeps in memory.
//!
//! The host asks for room with `input`, writes the request there, calls `run`, and reads as many bytes as that says
//! from `output`.

use std::sync::{Mutex, MutexGuard, PoisonError};

use adzuki_core::Date;
use adzuki_rava::{Rava, Response, Wish};
use serde_json::{Value, json};

static INPUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static OUTPUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static RAVA: Mutex<Option<Rava>> = Mutex::new(None);
/// The browser's day: a module knows no time zone.
static TODAY: Mutex<Option<Date>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[unsafe(no_mangle)]
pub extern "C" fn input(length: usize) -> *mut u8 {
    let mut i = lock(&INPUT);
    *i = vec![0; length];
    i.as_mut_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn output() -> *const u8 {
    lock(&OUTPUT).as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn run() -> usize {
    let asked = std::mem::take(&mut *lock(&INPUT));
    let end = asked
        .iter()
        .position(|b| *b == b'\n')
        .unwrap_or(asked.len());
    let head = serde_json::from_slice(&asked[..end]).unwrap_or_default();
    let body = asked.get(end + 1..).unwrap_or_default();
    let (head, body) = answer(&head, body);
    let mut out = head.to_string().into_bytes();
    out.push(b'\n');
    out.extend(body);
    let length = out.len();
    *lock(&OUTPUT) = out;
    length
}

fn answer(v: &Value, body: &[u8]) -> (Value, Vec<u8>) {
    let text = |k: &str| v[k].as_str().unwrap_or("");
    let number = |k: &str| usize::try_from(v[k].as_u64().unwrap_or(0)).unwrap_or(0);
    let mut date = text("today").splitn(3, '-').map(|n| n.parse().ok());
    if let (Some(Some(y)), Some(Some(m)), Some(Some(d))) = (date.next(), date.next(), date.next()) {
        let y: u16 = y;
        let whole = |n: u16| Some(i64::from(n));
        *lock(&TODAY) = whole(m)
            .zip(whole(d))
            .and_then(|(m, d)| Date::new(y.into(), m, d));
    }
    let mut rava = lock(&RAVA);
    if text("do") == "open" {
        let today = || lock(&TODAY).unwrap_or_else(Date::today_utc);
        let r = Rava::new(&[text("ledger").to_owned()], None, today);
        let r = r.resume(text("token").to_owned(), number("version"), number("kept"));
        let r = match rava.as_ref() {
            Some(before) => r.after(before),
            None => r,
        };
        *rava = Some(if v["github"] == true {
            r.from_github()
        } else {
            r
        });
    }
    let Some(r) = rava.as_mut() else {
        return (json!({"status": 404, "headers": []}), Vec::new());
    };
    r.keep(number("kept"));
    let target = text("target");
    // the service worker keeps the choice, as a cookie can't be
    let mut wish = Wish::of(text("chosen"), text("language"));
    wish.veiled = v["veil"] == "on";
    let done: Response = match text("do") {
        "get" => r.respond(target, wish),
        "post" => r.post(target, text("token"), body, wish),
        _ => return (json!({"version": r.version(0)}), Vec::new()),
    };
    let head = json!({"status": done.status, "headers": done.headers(), "version": r.version(0)});
    (head, done.body)
}
