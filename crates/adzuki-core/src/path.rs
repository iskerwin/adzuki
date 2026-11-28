//! Logical `/`-separated paths, normalized like Python's `os.path.normpath`.

pub fn is_absolute(p: &str) -> bool {
    p.starts_with('/')
}

/// Directory part, like `os.path.dirname`.
pub fn dirname(p: &str) -> &str {
    match p.rfind('/') {
        Some(0) => "/",
        Some(i) => &p[..i],
        None => "",
    }
}

/// `os.path.join(base, rel)` followed by `normpath`.
pub fn join(base: &str, rel: &str) -> String {
    if is_absolute(rel) {
        normalize(rel)
    } else {
        normalize(&format!("{base}/{rel}"))
    }
}

/// Collapse `.`, `..` and repeated separators. `..` above the root stays at the root.
pub fn normalize(p: &str) -> String {
    let abs = is_absolute(p);
    let mut parts: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|&l| l != "..") {
                    parts.pop();
                } else if !abs {
                    parts.push("..");
                }
            }
            _ => parts.push(part),
        }
    }
    let body = parts.join("/");
    match (abs, body.is_empty()) {
        (true, _) => format!("/{body}"),
        (false, true) => ".".to_owned(),
        (false, false) => body,
    }
}

/// `os.path.relpath(p, base)` for absolute, normalized `p` and `base`.
pub fn relative(p: &str, base: &str) -> String {
    let parts = |s: &str| {
        s.split('/')
            .filter(|c| !c.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let (p, base) = (parts(p), parts(base));
    let common = p.iter().zip(&base).take_while(|(a, b)| a == b).count();
    let mut out: Vec<&str> = vec![".."; base.len() - common];
    out.extend(p[common..].iter().map(String::as_str));
    if out.is_empty() {
        ".".to_owned()
    } else {
        out.join("/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_like_python() {
        assert_eq!(normalize("/a/./b//c/../d"), "/a/b/d");
        assert_eq!(normalize("/../a"), "/a");
        assert_eq!(normalize("a/../../b"), "../b");
        assert_eq!(normalize(""), ".");
        assert_eq!(join("/l/journals", "../prices.bean"), "/l/prices.bean");
        assert_eq!(join("/l", "/abs/x.bean"), "/abs/x.bean");
        assert_eq!(dirname("/l/main.bean"), "/l");
        assert_eq!(dirname("/main.bean"), "/");
        assert_eq!(relative("/l/j/a.bean", "/l"), "j/a.bean");
        assert_eq!(relative("/x/a.bean", "/l/m"), "../../x/a.bean");
        assert_eq!(relative("/l", "/l"), ".");
    }
}
