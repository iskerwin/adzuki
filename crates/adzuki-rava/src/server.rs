//! The HTTP side: a loopback socket, a thread for each connection, and the headers every answer carries.
//!
//! Its own, for what a browser on this machine needs of HTTP/1.1 and no more. A browser keeps connections open, and
//! opens some before it has anything to ask: each has its own thread, so none waits for another.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::{Rava, Response};

/// The most connections at once; a browser opens six to an address.
const CONNECTIONS: usize = 256;
/// How long a connection may say nothing, or take nothing of an answer.
const PATIENCE: Duration = Duration::from_secs(60);
/// The most bytes of a request's line and headers.
const LARGEST_HEAD: u64 = 64 << 10;
/// The most bytes a request may bring: a document, or a file's source.
const LARGEST: u64 = 64 << 20;

pub struct Server {
    listener: TcpListener,
    port: u16,
}

/// Listens on 127.0.0.1 only; port 0 takes a free one.
pub fn bind(port: u16) -> io::Result<Server> {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))?;
    let port = listener.local_addr()?.port();
    Ok(Server { listener, port })
}

/// A request's line and headers.
struct Head {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    /// How many bytes follow.
    length: u64,
    /// Whether the connection stays open after the answer.
    stays: bool,
}

/// Why there is no request to answer.
enum Broken {
    /// The browser is done with the connection, or gone.
    Over,
    Bad(u16, &'static str),
}

impl From<io::Error> for Broken {
    fn from(_: io::Error) -> Self {
        Self::Over
    }
}

impl Head {
    fn read(from: &mut impl BufRead) -> Result<Self, Broken> {
        let mut from = from.take(LARGEST_HEAD);
        let mut line = || -> Result<String, Broken> {
            let mut bytes = Vec::new();
            from.read_until(b'\n', &mut bytes)?;
            if bytes.pop() != Some(b'\n') {
                return Err(match from.limit() {
                    0 => Broken::Bad(431, "Too large"),
                    _ => Broken::Over,
                });
            }
            if bytes.last() == Some(&b'\r') {
                bytes.pop();
            }
            String::from_utf8(bytes).map_err(|_| Broken::Bad(400, "Bad request"))
        };
        let bad = || Broken::Bad(400, "Bad request");
        let first = line()?;
        let parts: Vec<&str> = first.split(' ').collect();
        let [method, target, version @ ("HTTP/1.1" | "HTTP/1.0")] = parts[..] else {
            return Err(bad());
        };
        if !target.starts_with('/') {
            return Err(bad());
        }
        let mut head = Self {
            method: method.to_owned(),
            target: target.to_owned(),
            headers: Vec::new(),
            length: 0,
            stays: version == "HTTP/1.1",
        };
        loop {
            let l = line()?;
            if l.is_empty() {
                break;
            }
            let (name, value) = l.split_once(':').ok_or_else(bad)?;
            // a line continued from the one before, or a name no two readers would read alike
            if name.is_empty() || name.contains(|c: char| c.is_whitespace() || c.is_control()) {
                return Err(bad());
            }
            let name = name.to_ascii_lowercase();
            if matches!(
                &*name,
                "host" | "origin" | "authorization" | "content-length"
            ) && head.has(&name)
            {
                return Err(bad());
            }
            head.headers.push((name, value.trim().to_owned()));
        }
        if head.has("transfer-encoding") {
            return Err(Broken::Bad(411, "Its length has to be told"));
        }
        if head.has("content-length") {
            let n = head.header("content-length");
            if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                return Err(bad());
            }
            head.length = n.parse().map_err(|_| bad())?;
        }
        if head.header("connection").eq_ignore_ascii_case("close") {
            head.stays = false;
        }
        Ok(head)
    }

    fn has(&self, name: &str) -> bool {
        self.headers.iter().any(|(n, _)| n == name)
    }

    /// The header's value; nothing when there is none.
    fn header(&self, name: &str) -> &str {
        let found = self.headers.iter().find(|(n, _)| n == name);
        found.map_or("", |(_, v)| v)
    }
}

/// One less connection once its thread ends, however it does.
struct Counted(Arc<AtomicUsize>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Server {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Answers requests until the process ends.
    pub fn run(self, rava: Rava) {
        let shared = Arc::new((self, rava));
        let open = Arc::new(AtomicUsize::new(0));
        loop {
            let Ok((stream, _)) = shared.0.listener.accept() else {
                // out of files, say: not to be asked again at once
                std::thread::sleep(Duration::from_millis(20));
                continue;
            };
            open.fetch_add(1, Ordering::Relaxed);
            let counted = Counted(Arc::clone(&open));
            if open.load(Ordering::Relaxed) > CONNECTIONS {
                continue;
            }
            let shared = Arc::clone(&shared);
            // a thread that can't be started drops the connection
            let _ = std::thread::Builder::new().spawn(move || {
                let _counted = counted;
                let _ = shared.0.converse(&shared.1, &stream);
            });
        }
    }

    /// One connection's requests, one after another.
    fn converse(&self, rava: &Rava, stream: &TcpStream) -> io::Result<()> {
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        stream.set_nodelay(true)?;
        let mut from = BufReader::new(stream);
        loop {
            let head = match Head::read(&mut from) {
                Ok(h) => h,
                Err(Broken::Over) => return Ok(()),
                Err(Broken::Bad(status, why)) => {
                    send(stream, Response::text(status, why), true, false)?;
                    // closed with something still to be read, the answer would be lost
                    stream.shutdown(Shutdown::Write)?;
                    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
                    io::copy(&mut from.take(LARGEST_HEAD * 16), &mut io::sink())?;
                    return Ok(());
                }
            };
            if head.length > 0 && head.header("expect").eq_ignore_ascii_case("100-continue") {
                (&*stream).write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
            }
            let mut body = (&mut from).take(head.length);
            let response = self.answer(rava, &head, &mut body)?;
            // what wasn't wanted is read all the same: closed on, a browser would lose the answer
            io::copy(&mut body, &mut io::sink())?;
            if body.limit() > 0 {
                return Ok(());
            }
            send(stream, response, head.method != "HEAD", head.stays)?;
            if !head.stays {
                return Ok(());
            }
        }
    }

    fn answer(&self, rava: &Rava, head: &Head, body: &mut impl Read) -> io::Result<Response> {
        let (host, language) = (head.header("host"), head.header("accept-language"));
        if !self.is_own_host(host) {
            return Ok(Response::text(403, "Open Rava at the address it printed"));
        }
        let own = format!("http://{host}");
        let bearer = head
            .header("authorization")
            .strip_prefix("Bearer ")
            .unwrap_or("");
        // a program sends no Origin; a page of another site does
        if head.has("origin") && head.header("origin") != own && rava.api_path(&head.target) {
            return Ok(Response::text(403, "Not from a page of another site"));
        }
        if rava.api_path(&head.target) {
            if head.length > LARGEST {
                return Ok(Response::text(413, "Too large"));
            }
            let mut all = Vec::new();
            if head.method == "POST" {
                body.read_to_end(&mut all)?;
                if all.len() as u64 != head.length {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
            }
            let answer = rava.api(&head.method, &head.target, bearer, &all);
            return Ok(answer.unwrap_or_else(|| Response::text(404, "Not found")));
        }
        Ok(match &*head.method {
            "GET" | "HEAD" => rava.respond(&head.target, language),
            // another site's page can send this server a request, but not from this address
            "POST" if head.header("origin") != own => {
                Response::text(403, "Not from a page of Rava")
            }
            "POST" => {
                let token = head.header("x-rava-token");
                if token != rava.token() {
                    rava.post(&head.target, token, &[], language)
                } else if head.length > LARGEST {
                    Response::text(413, "Too large")
                } else {
                    let mut all = Vec::new();
                    body.read_to_end(&mut all)?;
                    if all.len() as u64 != head.length {
                        // cut short: nothing is written from a part
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    rava.post(&head.target, token, &all, language)
                }
            }
            _ => Response::text(405, "Method not allowed"),
        })
    }

    /// Whether the browser asked for this server by a loopback name: a site whose name is made to resolve to
    /// 127.0.0.1 can't read the ledger.
    fn is_own_host(&self, host: &str) -> bool {
        ["127.0.0.1", "localhost"].iter().any(|name| {
            host == format!("{name}:{}", self.port) || (self.port == 80 && host == *name)
        })
    }
}

fn send(mut to: &TcpStream, r: Response, whole: bool, stays: bool) -> io::Result<()> {
    let policy = if r.framed {
        // a document, which a page of ours shows beside its list
        "default-src 'none'; img-src 'self'; object-src 'self'; style-src 'unsafe-inline'; \
         base-uri 'none'; form-action 'none'; frame-ancestors 'self'"
    } else {
        "default-src 'none'; style-src 'self'; script-src 'self'; connect-src 'self'; frame-src 'self'; \
         form-action 'self'; base-uri 'none'; frame-ancestors 'none'"
    };
    let length = r.body.len().to_string();
    let headers = [
        ("Content-Type", r.content_type),
        ("Content-Length", &length),
        ("Connection", if stays { "keep-alive" } else { "close" }),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
        ("Referrer-Policy", "no-referrer"),
        ("Content-Security-Policy", policy),
    ];
    let more = [
        ("Location", r.location.as_deref()),
        ("Content-Disposition", r.disposition.as_deref()),
    ];
    let more = more.into_iter().filter_map(|(n, v)| Some((n, v?)));
    let mut out = format!("HTTP/1.1 {} {}\r\n", r.status, reason(r.status));
    for (name, value) in headers.into_iter().chain(more) {
        // a line break in a value would begin a header of its own
        if !value.contains(|c: char| c.is_control()) {
            out += &format!("{name}: {value}\r\n");
        }
    }
    let mut out = (out + "\r\n").into_bytes();
    if whole {
        out.extend(r.body);
    }
    to.write_all(&out)
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Content Too Large",
        422 => "Unprocessable Content",
        431 => "Request Header Fields Too Large",
        _ => "Internal Server Error",
    }
}
