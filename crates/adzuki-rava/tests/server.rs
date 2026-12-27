//! The HTTP side, over a real socket.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_rava::{Rava, bind};

/// A server of a small ledger, its port and its token. It runs until the tests end.
fn server(name: &str) -> (u16, String) {
    let dir = std::env::temp_dir().join(format!("adzuki-server-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.bean");
    std::fs::write(&main, "2020-01-01 open Assets:Bank\n").unwrap();
    let today = Date::new(2021, 6, 15).unwrap();
    let rava = Rava::new(
        &[main.to_str().unwrap().to_owned()],
        Some(Lang::En),
        move || today,
    );
    let token = rava.token().to_owned();
    let server = bind(0).unwrap();
    let port = server.port();
    std::thread::spawn(move || server.run(rava));
    (port, token)
}

fn connect(port: u16) -> TcpStream {
    let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s
}

/// One answer: its status, headers and body.
fn answer(s: &mut TcpStream) -> (u16, String, Vec<u8>) {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut b = [0];
        s.read_exact(&mut b).unwrap();
        head.push(b[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let length = head.split("Content-Length: ").nth(1).unwrap();
    let mut body = vec![0; length.split("\r\n").next().unwrap().parse().unwrap()];
    s.read_exact(&mut body).unwrap();
    (status, head, body)
}

/// The status of a request sent as it is, on a connection of its own, which closes after it.
fn status(port: u16, request: &str) -> u16 {
    let mut s = connect(port);
    s.write_all(request.as_bytes()).unwrap();
    let mut all = String::new();
    s.read_to_string(&mut all).unwrap();
    all.split(' ').nth(1).unwrap().parse().unwrap()
}

#[test]
fn no_connection_waits_for_another() {
    let (port, _) = server("many");
    // opened together, some saying nothing yet, all kept open
    let mut all: Vec<TcpStream> = (0..60).map(|_| connect(port)).collect();
    for s in all.iter_mut().rev().step_by(2) {
        let get = format!("GET /version HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n");
        // two on one connection, at once
        s.write_all(get.repeat(2).as_bytes()).unwrap();
        assert_eq!((answer(s).0, answer(s).0), (200, 200));
    }
}

#[test]
fn what_is_not_a_request_is_refused() {
    let (port, _) = server("bad");
    let host = format!("Host: 127.0.0.1:{port}\r\n");
    let one = |line: &str, more: &str| {
        status(port, &format!("{line}\r\n{more}Connection: close\r\n\r\n"))
    };
    assert_eq!(one("GET /version HTTP/1.1", &host), 200);
    assert_eq!(one("GET /version HTTP/1.1", "Host: evil.example\r\n"), 403);
    assert_eq!(one("GET /version HTTP/1.1", ""), 403);
    assert_eq!(one("GET /version HTTP/1.1", &host.repeat(2)), 400);
    assert_eq!(one("GET http://evil.example/ HTTP/1.1", &host), 400);
    assert_eq!(one("GET /version HTTP/2", &host), 400);
    assert_eq!(one("GET /version", &host), 400);
    assert_eq!(
        one("GET /version HTTP/1.1", &format!("{host}no colon\r\n")),
        400
    );
    assert_eq!(
        one(
            "GET /version HTTP/1.1",
            &format!("{host}Content-Length : 3\r\n")
        ),
        400
    );
    assert_eq!(
        one(
            "GET /version HTTP/1.1",
            &format!("{host}Content-Length: +3\r\n")
        ),
        400
    );
    assert_eq!(
        one(
            "POST /edit/add HTTP/1.1",
            &format!("{host}Transfer-Encoding: chunked\r\n")
        ),
        411
    );
    assert_eq!(one("PUT /version HTTP/1.1", &host), 405);
    assert_eq!(
        one(&format!("GET /{} HTTP/1.1", "a".repeat(70_000)), &host),
        431
    );
}

#[test]
fn a_post_needs_the_origin_and_the_token() {
    let (port, token) = server("post");
    let post = |origin: &str, token: &str, body: &str| {
        let mut s = connect(port);
        let n = body.len();
        let head = format!(
            "POST /edit/import HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: {origin}\r\nX-Rava-Token: {token}\r\n\
             Content-Length: {n}\r\n\r\n"
        );
        s.write_all((head + body).as_bytes()).unwrap();
        let first = answer(&mut s).0;
        // the body refused isn't taken for the next request
        let next = format!(
            "HEAD /version HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        );
        s.write_all(next.as_bytes()).unwrap();
        let mut rest = String::new();
        s.read_to_string(&mut rest).unwrap();
        assert!(
            rest.starts_with("HTTP/1.1 200 ") && rest.ends_with("\r\n\r\n"),
            "{rest}"
        );
        first
    };
    let own = format!("http://127.0.0.1:{port}");
    assert_eq!(post(&own, &token, "{\"entries\": []}"), 400);
    assert_eq!(post(&own, &token, "not json"), 400);
    assert_eq!(post(&own, "another", "GET / HTTP/1.1\r\n\r\n"), 403);
    assert_eq!(post("http://evil.example", &token, "{}"), 403);
}

#[test]
fn a_request_cut_short_writes_nothing() {
    let (port, token) = server("cut");
    let mut s = connect(port);
    let head = format!(
        "POST /edit/statement?name=x HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n\
         X-Rava-Token: {token}\r\nContent-Length: 100\r\n\r\nhalf"
    );
    s.write_all(head.as_bytes()).unwrap();
    s.shutdown(std::net::Shutdown::Write).unwrap();
    let mut rest = Vec::new();
    s.read_to_end(&mut rest).unwrap();
    assert!(rest.is_empty());
}

#[test]
fn a_chosen_language_is_kept_in_a_cookie() {
    let (port, token) = server("language");
    let host = format!("Host: localhost:{port}\r\n");
    let page = |cookie: &str| {
        let mut s = connect(port);
        let get = format!("GET /options/ HTTP/1.1\r\n{host}Cookie: {cookie}\r\n\r\n");
        s.write_all(get.as_bytes()).unwrap();
        let html = String::from_utf8(answer(&mut s).2).unwrap();
        let pressed = html
            .split("<button type=\"button\" data-language=\"")
            .skip(1);
        let pressed: Vec<&str> = pressed
            .filter(|b| {
                b.split('>')
                    .next()
                    .unwrap()
                    .contains("aria-pressed=\"true\"")
            })
            .map(|b| b.split('"').next().unwrap())
            .collect();
        (html.contains("<html lang=\"zh-CN\""), pressed.join(" "))
    };
    // before the server's own `--lang`, which is English
    assert_eq!(page("a=b; rava-language=zh; c=d"), (true, "zh".into()));
    assert_eq!(page("rava-language=en"), (false, "en".into()));
    for none in ["", "a=b", "rava-language=xx", "x-rava-language=zh"] {
        assert_eq!(page(none), (false, "auto".into()), "{none}");
    }
    let send = |what: &str, body: &str| {
        let mut s = connect(port);
        let n = body.len();
        let post = format!(
            "POST /edit/{what} HTTP/1.1\r\n{host}Origin: http://localhost:{port}\r\n\
             X-Rava-Token: {token}\r\nContent-Length: {n}\r\n\r\n{body}"
        );
        s.write_all(post.as_bytes()).unwrap();
        let (status, head, _) = answer(&mut s);
        let cookie = head.split("Set-Cookie: ").nth(1);
        let cookie = cookie.map(|c| c.split("\r\n").next().unwrap().to_owned());
        (status, cookie.unwrap_or_default())
    };
    let choose = |body: &str| send("language", body);
    let (status, cookie) = choose(r#"{"language":"zh"}"#);
    assert_eq!(status, 200);
    assert!(
        cookie.starts_with("rava-language=zh; Path=/; Max-Age=31536000;"),
        "{cookie}"
    );
    assert!(choose(r#"{"language":"auto"}"#).1.contains("Max-Age=0"));
    assert_eq!(choose(r#"{"language":"fr"}"#), (400, String::new()));
    let (status, cookie) = send("veil", r#"{"veil":"on"}"#);
    assert_eq!(status, 200);
    assert!(
        cookie.starts_with("rava-veil=on; Path=/; Max-Age=31536000;"),
        "{cookie}"
    );
    assert!(
        send("veil", r#"{"veil":"off"}"#)
            .1
            .starts_with("rava-veil=; Path=/; Max-Age=0;")
    );
    assert_eq!(send("veil", r#"{"veil":1}"#), (400, String::new()));
}
