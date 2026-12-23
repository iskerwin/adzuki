//! Query strings, as HTML forms write them.

/// A part of a path, where `+` is itself.
pub fn path_part(s: &str) -> String {
    decode(&s.replace('+', "%2B"))
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |j: usize| b.get(j).and_then(|c| (*c as char).to_digit(16));
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if let (Some(h), Some(l)) = (hex(i + 1), hex(i + 2)) => {
                out.push((h * 16 + l) as u8);
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn encode(s: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~:".contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// The first value of `name`, or nothing.
pub fn get(query: &str, name: &str) -> String {
    query
        .split('&')
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| decode(k) == name)
        .map_or(String::new(), |(_, v)| decode(v))
}

/// Every parameter, in order.
pub fn all(query: &str) -> Vec<(String, String)> {
    let parts = query.split('&').filter(|p| !p.is_empty());
    let parts = parts.map(|p| p.split_once('=').unwrap_or((p, "")));
    parts.map(|(k, v)| (decode(k), decode(v))).collect()
}

/// `?a=1&b=2` of the parameters with a value; nothing without any.
pub fn query(params: &[(&str, &str)]) -> String {
    let v: Vec<String> = params
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{k}={}", encode(v)))
        .collect();
    if v.is_empty() {
        String::new()
    } else {
        format!("?{}", v.join("&"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_back() {
        let v = "payee:\"咖啡 & tea\" 100%+#a";
        let q = query(&[("time", ""), ("filter", v)]);
        assert_eq!(get(&q[1..], "filter"), v);
        assert_eq!(get(&q[1..], "time"), "");
        assert_eq!(get("a=%zz%4&b=x+y", "a"), "%zz%4");
        assert_eq!(get("a=1&b=x+y", "b"), "x y");
    }
}
