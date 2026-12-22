//! Python's rules for reading text that adzuki shares across crates: `str.isspace`, `str.strip()`, and the digits
//! `int` and `Decimal` read, from the tables `oracle/gen_pystr.py` writes.

use crate::pystr_tables::{SPACES, ZEROS};

/// Python's `str.isspace()` for one character.
pub fn is_space(c: char) -> bool {
    SPACES.binary_search(&c).is_ok()
}

/// Python's `str.strip()`.
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// The value of a decimal digit (Unicode category Nd), as Python's `unicodedata.decimal` gives it.
pub fn decimal_digit(c: char) -> Option<u8> {
    let c = c as u32;
    let k = ZEROS.partition_point(|&z| z <= c).checked_sub(1)?;
    u8::try_from(c - ZEROS[k]).ok().filter(|&d| d < 10)
}

/// What CPython's `_decimal` makes of a string before reading it as a number: underscores dropped, Python's white
/// space read as a space and stripped at either end, any other character beyond ASCII read only as a decimal digit
/// (`None` for one that isn't).
pub fn numeric_as_ascii(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '_' => {}
            c if is_space(c) => out.push(' '),
            c if c.is_ascii() => out.push(c),
            c => out.push(char::from(b'0' + decimal_digit(c)?)),
        }
    }
    Some(out.trim_matches(' ').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_and_spaces_as_python_reads_them() {
        assert_eq!(decimal_digit('7'), Some(7));
        assert_eq!(decimal_digit('٣'), Some(3));
        assert_eq!(decimal_digit('９'), Some(9));
        assert_eq!(decimal_digit('𝟏'), Some(1));
        // a superscript is a digit to `str.isdigit` but not a decimal one
        assert_eq!(decimal_digit('¹'), None);
        assert_eq!(decimal_digit('a'), None);
        assert!(is_space('\x1c') && is_space('\u{85}') && is_space('\u{3000}'));
        assert!(!is_space('\u{200b}') && !is_space('\u{180e}'));
        assert_eq!(strip("\x1f a \u{a0}"), "a");
    }
}
