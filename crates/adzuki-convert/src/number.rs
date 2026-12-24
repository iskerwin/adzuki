//! Numbers, which the two tools read differently: `1,000` is 1 to hledger and 1000 to ledger.

use adzuki_core::Decimal;

/// More digits than this could be lost in a sum.
const DIGITS: usize = 24;

fn decimal(int: &str, frac: &str, power: i32) -> Result<Decimal, String> {
    let digits: String = int.chars().chain(frac.chars()).collect();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err("not a number".into());
    }
    let significant = digits.trim_start_matches('0');
    if significant.len() > DIGITS || power.unsigned_abs() as usize > DIGITS {
        return Err(format!("numbers of more than {DIGITS} digits aren't read"));
    }
    let coef: u128 = if significant.is_empty() {
        0
    } else {
        significant.parse().map_err(|_| "not a number")?
    };
    let exp = power - i32::try_from(frac.len()).map_err(|_| "not a number")?;
    if exp > 0 {
        // written out, so that it has no exponent of its own
        let coef = coef
            .checked_mul(10u128.pow(exp.unsigned_abs()))
            .ok_or("not a number")?;
        return Ok(Decimal::new(false, coef, 0));
    }
    Ok(Decimal::new(false, coef, exp))
}

/// hledger's reading of `s`, which holds digits, marks and perhaps an exponent. `mark` is the decimal mark declared
/// for it, if any.
pub fn hledger(s: &str, mark: Option<char>) -> Result<Decimal, String> {
    let (s, power) = match s.find(['e', 'E']) {
        Some(i) => (
            &s[..i],
            s[i + 1..]
                .trim_start_matches('+')
                .parse::<i32>()
                .map_err(|_| "not a number")?,
        ),
        None => (s, 0),
    };
    let marks: Vec<(usize, char)> = s
        .char_indices()
        .filter(|(_, c)| ".,".contains(*c))
        .collect();
    let at = match (mark, marks.last()) {
        (_, None) => None,
        (Some(m), _) => marks.iter().find(|x| x.1 == m).map(|x| x.0),
        (None, Some(&(i, last))) => {
            let same = marks.iter().filter(|x| x.1 == last).count();
            match (same, marks.len()) {
                (1, _) => Some(i),
                (n, all) if n == all => None,
                _ => return Err(format!("{s:?} has its marks in no order hledger reads")),
            }
        }
    };
    let (int, frac) = match at {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, ""),
    };
    if !frac.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("{s:?} has something after its decimal mark"));
    }
    let int: String = int.chars().filter(char::is_ascii_digit).collect();
    decimal(&int, frac, power)
}

/// ledger's reading of `s`. `comma` says that the commodity is written with a decimal comma, and is set when `s`
/// shows it.
pub fn ledger(s: &str, comma: &mut bool) -> Result<Decimal, String> {
    let wrong = || format!("ledger doesn't read {s:?} as a number");
    let mut decimal_at = None;
    let (mut offset, mut seen_comma, mut seen_period) = (0, false, false);
    let (mut commas_over, mut periods_over) = (false, false);
    for (i, c) in s.char_indices().rev() {
        match c {
            '.' => {
                if periods_over {
                    return Err(wrong());
                }
                if *comma || seen_comma {
                    if offset % 3 != 0 {
                        return Err(wrong());
                    }
                    commas_over |= *comma;
                    *comma = true;
                } else {
                    periods_over = true;
                    decimal_at = Some(i);
                    offset = 0;
                }
                seen_period = true;
            }
            ',' => {
                if commas_over {
                    return Err(wrong());
                }
                if *comma {
                    if seen_period {
                        return Err(wrong());
                    }
                    commas_over = true;
                    decimal_at = Some(i);
                    offset = 0;
                } else if offset % 3 != 0 {
                    if seen_comma || seen_period {
                        return Err(wrong());
                    }
                    *comma = true;
                    commas_over = true;
                    decimal_at = Some(i);
                    offset = 0;
                } else {
                    periods_over = true;
                }
                seen_comma = true;
            }
            _ => offset += 1,
        }
    }
    let (int, frac) = match decimal_at {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, ""),
    };
    let int: String = int.chars().filter(char::is_ascii_digit).collect();
    decimal(&int, frac, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_as_hledger_reads_them() {
        let read = |s, m| hledger(s, m).unwrap().to_string();
        assert_eq!(read("1,000", None), "1.000");
        assert_eq!(read("1,000", Some('.')), "1000");
        assert_eq!(read("1.234,5", None), "1234.5");
        assert_eq!(read("1,000,000", None), "1000000");
        assert_eq!(read("1 000'000_000.5", None), "1000000000.5");
        assert_eq!(read("10.", None), "10");
        assert_eq!(read("1E-6", None), "0.000001");
        assert_eq!(read("1.5E3", None), "1500");
        assert!(hledger("1,000.00,0", None).is_err());
    }

    #[test]
    fn marks_as_ledger_reads_them() {
        let read = |s| ledger(s, &mut false).unwrap().to_string();
        assert_eq!(read("1,000"), "1000");
        assert_eq!(read("1,00"), "1.00");
        assert_eq!(read("1.000"), "1.000");
        assert_eq!(read("1.000,00"), "1000.00");
        assert_eq!(read("1,000.00"), "1000.00");
        let mut comma = false;
        ledger("1,5", &mut comma).unwrap();
        assert_eq!(ledger("1,000", &mut comma).unwrap().to_string(), "1.000");
    }
}
