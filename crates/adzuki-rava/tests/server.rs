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
