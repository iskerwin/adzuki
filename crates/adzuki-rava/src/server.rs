//! The HTTP side: a loopback socket, a few threads, and the headers every answer carries.

use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tiny_http::{Header, Method, Request};

use crate::{Rava, Response};

const THREADS: usize = 4;
/// The most bytes a request may bring: a document, or a file's source.
const LARGEST: u64 = 64 << 20;

pub struct Server {
    http: tiny_http::Server,
    port: u16,
}

/// Listens on 127.0.0.1 only; port 0 takes a free one.
pub fn bind(port: u16) -> io::Result<Server> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let http = tiny_http::Server::http(address).map_err(io::Error::other)?;
    let port = http.server_addr().to_ip().map_or(port, |a| a.port());
    Ok(Server { http, port })
}

impl Server {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Answers requests until the process ends.
    pub fn run(self, rava: Rava) {
        let shared = Arc::new((self, rava));
        let threads: Vec<_> = (0..THREADS)
            .map(|_| {
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || {
                    let (server, rava) = &*shared;
                    while let Ok(request) = server.http.recv() {
                        server.answer(rava, request);
                    }
                })
            })
            .collect();
        for t in threads {
            let _ = t.join();
        }
    }

    fn answer(&self, rava: &Rava, mut request: Request) {
        let header = |name: &'static str| {
            let found = request.headers().iter().find(|h| h.field.equiv(name));
            found.map_or(String::new(), |h| h.value.to_string())
        };
        let (host, language) = (header("Host"), header("Accept-Language"));
        let response = if !self.is_own_host(&host) {
            Response::text(403, "Open Rava at the address it printed")
        } else {
            match request.method() {
                Method::Get | Method::Head => rava.respond(request.url(), &language),
                // another site's page can send this server a request, but not from this address
                Method::Post if header("Origin") != format!("http://{host}") => {
                    Response::text(403, "Not from a page of Rava")
                }
                Method::Post => {
                    let (token, target) = (header("X-Rava-Token"), request.url().to_owned());
                    if token != rava.token() {
                        rava.post(&target, &token, &[], &language)
                    } else {
                        let mut body = Vec::new();
                        let read = request.as_reader().take(LARGEST + 1).read_to_end(&mut body);
                        match read {
                            Ok(n) if n as u64 <= LARGEST => {
                                rava.post(&target, &token, &body, &language)
                            }
                            Ok(_) => Response::text(413, "Too large"),
                            Err(_) => return,
                        }
                    }
                }
                _ => Response::text(405, "Method not allowed"),
            }
        };
        let mut out =
            tiny_http::Response::from_data(response.body).with_status_code(response.status);
        let headers = [
            ("Content-Type", response.content_type),
            ("Cache-Control", "no-store"),
            ("X-Content-Type-Options", "nosniff"),
            ("Referrer-Policy", "no-referrer"),
            (
                "Content-Security-Policy",
                if response.framed {
                    // a document, which a page of ours shows beside its list
                    "default-src 'none'; img-src 'self'; object-src 'self'; style-src 'unsafe-inline'; \
                     base-uri 'none'; form-action 'none'; frame-ancestors 'self'"
                } else {
                    "default-src 'none'; style-src 'self'; script-src 'self'; connect-src 'self'; frame-src 'self'; form-action 'self'; \
                 base-uri 'none'; frame-ancestors 'none'"
                },
            ),
        ];
        let location = response.location.as_deref();
        let location = location.map(|l| ("Location", l));
        let disposition = response.disposition.as_deref();
        let disposition = disposition.map(|d| ("Content-Disposition", d));
        for (name, value) in headers.into_iter().chain(location).chain(disposition) {
            if let Ok(h) = Header::from_bytes(name, value) {
                out.add_header(h);
            }
        }
        // the browser may be gone by now
        let _ = request.respond(out);
    }

    /// Whether the browser asked for this server by a loopback name: a site whose name is made to resolve to
    /// 127.0.0.1 can't read the ledger.
    fn is_own_host(&self, host: &str) -> bool {
        ["127.0.0.1", "localhost"].iter().any(|name| {
            host == format!("{name}:{}", self.port) || (self.port == 80 && host == *name)
        })
    }
}
