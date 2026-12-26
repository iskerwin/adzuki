//! `file:` URIs and paths.

use std::str::FromStr;

use lsp_types::Uri;

/// The `file:` URI of an absolute path, every byte but the unreserved ones and `/` percent-encoded.
pub fn from_path(path: &str) -> Uri {
    let mut s = String::from("file://");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    Uri::from_str(&s).expect("a percent-encoded path is a URI")
}

/// The path of a `file:` URI, percent-decoded; `None` for another scheme or a path that isn't UTF-8.
pub fn to_path(uri: &Uri) -> Option<String> {
    let rest = uri.as_str().strip_prefix("file://")?;
    let rest = rest.split(['?', '#']).next()?;
    let mut bytes = Vec::with_capacity(rest.len());
    let b = rest.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            bytes.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_round_trip() {
        for p in [
            "/l/main.beancount",
            "/账本/日常 2024.bean",
            "/a b/c#d%e.bean",
        ] {
            let u = from_path(p);
            assert!(u.as_str().is_ascii(), "{u:?}");
            assert_eq!(to_path(&u).as_deref(), Some(p));
        }
        assert_eq!(
            to_path(&Uri::from_str("untitled:Untitled-1").unwrap()),
            None
        );
    }
}
