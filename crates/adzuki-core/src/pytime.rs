//! Python's `datetime` parsing, as importers and queries written for Beancount use it.

use regex::Regex;

use crate::Date;

/// Python's `datetime.strptime(text, format).date()`: the format made a regex, matched case-insensitively from the
/// start, all of the text consumed; year 1900, January and the 1st unless given. Any decimal digit (`٣`, `９`) is
/// read where `\d` is, as Python's `re` and `int` read it. Null where Python raises.
pub fn strptime(text: &str, format: &str) -> Option<Date> {
    const MONTHS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    const DAYS: [&str; 7] = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    // Python's alternatives for the names: longest first
    let names = |full: &[&str], short: bool| {
        let mut v: Vec<String> = full
            .iter()
            .map(|n| {
                if short {
                    n[..3].to_owned()
                } else {
                    (*n).to_owned()
                }
            })
            .collect();
        v.sort_by_key(|n| std::cmp::Reverse(n.len()));
        v.join("|")
    };
    let mut re = String::from("^(?i:");
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            let d = chars.next()?;
            let part = match d {
                'd' => "(?P<d>3[01]|[12]\\d|0[1-9]|[1-9]| [1-9])".to_owned(),
                'm' => "(?P<m>1[0-2]|0[1-9]|[1-9])".to_owned(),
                'Y' => "(?P<Y>\\d\\d\\d\\d)".to_owned(),
                'y' => "(?P<y>\\d\\d)".to_owned(),
                'j' => {
                    "(?P<j>36[0-6]|3[0-5]\\d|[12]\\d\\d|0[1-9]\\d|00[1-9]|[1-9]\\d|0[1-9]|[1-9])"
                        .to_owned()
                }
                'H' => "(?:2[0-3]|[0-1]\\d|\\d)".to_owned(),
                'I' => "(?:1[0-2]|0[1-9]|[1-9])".to_owned(),
                'M' => "(?:[0-5]\\d|\\d)".to_owned(),
                'S' => "(?P<S>6[0-1]|[0-5]\\d|\\d)".to_owned(),
                'f' => "(?:[0-9]{1,6})".to_owned(),
                'p' => "(?:am|pm)".to_owned(),
                'U' | 'W' => "(?:5[0-3]|[0-4]\\d|\\d)".to_owned(),
                'w' => "(?:[0-6])".to_owned(),
                'u' => "(?:[1-7])".to_owned(),
                'b' => format!("(?P<b>{})", names(&MONTHS, true)),
                'B' => format!("(?P<B>{})", names(&MONTHS, false)),
                'a' => format!("(?:{})", names(&DAYS, true)),
                'A' => format!("(?:{})", names(&DAYS, false)),
                '%' => "%".to_owned(),
                _ => return None,
            };
            re.push_str(&part);
        } else if crate::pystr::is_space(c) {
            // Python's `\s`, the separators `\x1c`–`\x1f` among it
            while chars.peek().is_some_and(|&x| crate::pystr::is_space(x)) {
                chars.next();
            }
            re.push_str("[\\s\\x1c-\\x1f]+");
        } else {
            re.push_str(&regex::escape(&c.to_string()));
        }
    }
    re.push(')');
    let caps = Regex::new(&re).ok()?.captures(text)?;
    if caps.get(0)?.end() != text.len() {
        return None;
    }
    let num = |k: &str| {
        caps.name(k).and_then(|m| {
            m.as_str()
                .trim()
                .chars()
                .map(|c| crate::pystr::decimal_digit(c).map(|d| char::from(b'0' + d)))
                .collect::<Option<String>>()?
                .parse::<i64>()
                .ok()
        })
    };
    let month_of = |k: &str| {
        caps.name(k).and_then(|m| {
            let m = m.as_str().to_lowercase();
            MONTHS
                .iter()
                .position(|n| n.starts_with(&m) && (k == "b" || **n == m))
        })
    };
    let year = match (num("Y"), num("y")) {
        (Some(y), _) => y,
        (None, Some(y)) if y <= 68 => 2000 + y,
        (None, Some(y)) => 1900 + y,
        _ => 1900,
    };
    let month = num("m")
        .or_else(|| {
            month_of("B")
                .or_else(|| month_of("b"))
                .map(|i| i as i64 + 1)
        })
        .unwrap_or(1);
    let day = num("d").unwrap_or(1);
    // `datetime` refuses the leap second the pattern takes
    if num("S").is_some_and(|s| s > 59) {
        return None;
    }
    match num("j") {
        // the day of the year decides the month and day
        Some(j) => Date::add_days(Date::new(year, 1, 1)?, j - 1),
        None => Date::new(year, month, day),
    }
}

#[cfg(test)]
mod tests {
    use super::strptime;

    #[test]
    fn formats_as_python_reads_them() {
        let d = |y, m, d| crate::Date::new(y, m, d);
        assert_eq!(strptime("2024-03-05", "%Y-%m-%d"), d(2024, 3, 5));
        assert_eq!(strptime("5/3/24", "%d/%m/%y"), d(2024, 3, 5));
        assert_eq!(strptime("Mar 15. 2024", "%b %d. %Y"), d(2024, 3, 15));
        assert_eq!(strptime("2024-03-05 extra", "%Y-%m-%d"), None);
        // the pattern takes a leap second, as `time.strptime` does, but a datetime has none
        assert_eq!(strptime("20240101000060", "%Y%m%d%H%M%S"), None);
        assert_eq!(strptime("20240101000059", "%Y%m%d%H%M%S"), d(2024, 1, 1));
        // `\d` and `int` read any decimal digit; `\s` takes Python's white space
        assert_eq!(strptime("２０２４0105", "%Y%m%d"), d(2024, 1, 5));
        assert_eq!(strptime("2024\x1c01 05", "%Y %m\x1c%d"), d(2024, 1, 5));
    }
}
