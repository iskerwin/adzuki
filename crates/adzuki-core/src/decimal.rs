//! Decimal numbers with Python `decimal` semantics under its default context
//! (28 significant digits, round half even), which is what Beancount uses.
//!
//! A value is `(-1)^neg × coef × 10^exp`. The exponent is kept, not
//! normalized, because Beancount infers display precision and tolerances
//! from it: `4.50` and `4.5` are different values here, as in Python.
//!
//! Arithmetic follows `_pydecimal`: compute exactly, then round to 28
//! digits. Exact intermediates use `BigUint`; results always fit a `u128`.

use std::cmp::Ordering;
use std::fmt;

use num_bigint::BigUint;

/// Significant digits of Python's default decimal context.
pub const PRECISION: u32 = 28;

/// Literals longer than this are refused (Python keeps them; see docs/deviations.md).
const MAX_DIGITS: usize = 38;

/// A decimal number as Python's `decimal.Decimal` holds it: sign,
/// coefficient and exponent, so `4.50` and `4.5` are different values that
/// compare equal. `==`, `<` and hashing are numeric, as in Python; use
/// [`Decimal::same_repr`] to compare representations, or [`exactly`] to make `==` do so.
#[derive(Clone, Copy)]
pub struct Decimal {
    neg: bool,
    coef: u128,
    exp: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecimalError {
    /// `x / 0`. Python raises `DivisionByZero` (or `InvalidOperation` for `0 / 0`).
    DivisionByZero,
    /// `0 / 0`.
    Undefined,
}

impl Decimal {
    pub const ZERO: Decimal = Decimal {
        neg: false,
        coef: 0,
        exp: 0,
    };

    pub fn new(neg: bool, coef: u128, exp: i32) -> Self {
        Self { neg, coef, exp }
    }

    /// Parse the digits of a Beancount number token: `123`, `1,234.50`, `10.`.
    /// The caller has already checked the comma grouping.
    pub fn from_literal(s: &str) -> Option<Self> {
        let (int, frac) = s.split_once('.').unwrap_or((s, ""));
        let digits: String = int
            .chars()
            .filter(|&c| c != ',')
            .chain(frac.chars())
            .collect();
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let significant = digits.trim_start_matches('0');
        if significant.len() > MAX_DIGITS {
            return None;
        }
        let coef = if significant.is_empty() {
            0
        } else {
            significant.parse().ok()?
        };
        Some(Self {
            neg: false,
            coef,
            exp: -i32::try_from(frac.len()).ok()?,
        })
    }

    /// `Decimal(s)` for finite values, as CPython's `_decimal` reads `s`: optional sign, digits with an optional
    /// fraction, optional exponent; underscores anywhere dropped, Python's white space stripped at either end, any
    /// decimal digit (`٣`, `９`) read as its value. `NaN` and `Infinity` are refused.
    pub fn from_python_str(s: &str) -> Option<Self> {
        let s = crate::pystr::numeric_as_ascii(s)?;
        let s = s.as_str();
        let (neg, s) = match s.as_bytes().first() {
            Some(b'-') => (true, &s[1..]),
            Some(b'+') => (false, &s[1..]),
            _ => (false, s),
        };
        let (mantissa, exp) = match s.find(['e', 'E']) {
            Some(i) => (&s[..i], s[i + 1..].parse::<i32>().ok()?),
            None => (s, 0),
        };
        let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        if !int.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit()) {
            return None;
        }
        if int.is_empty() && frac.is_empty() {
            return None;
        }
        let digits = format!("{int}{frac}");
        let significant = digits.trim_start_matches('0');
        if significant.len() > MAX_DIGITS {
            return None;
        }
        let coef = if significant.is_empty() {
            0
        } else {
            significant.parse().ok()?
        };
        let exp = exp.checked_sub(i32::try_from(frac.len()).ok()?)?;
        Some(Self { neg, coef, exp })
    }

    pub fn is_zero(self) -> bool {
        self.coef == 0
    }

    pub fn is_sign_negative(self) -> bool {
        self.neg
    }

    pub fn exponent(self) -> i32 {
        self.exp
    }

    pub fn coefficient(self) -> u128 {
        self.coef
    }

    /// `abs(x)`: like `-x` or `+x`, so the result is rounded to context.
    pub fn abs(self) -> Self {
        if self.neg { -self } else { self.plus() }
    }

    /// `+x`: zero loses its sign, and the result is rounded.
    pub fn plus(self) -> Self {
        fix(
            !self.is_zero() && self.neg,
            BigUint::from(self.coef),
            self.exp,
        )
    }

    /// `x / y`, which fails where Python raises: division by zero, `0 / 0`.
    pub fn checked_div(self, other: Self) -> Result<Self, DecimalError> {
        self.checked_div_in(other, PRECISION)
    }

    /// `x / y` in a context of `prec` significant digits (1 to 28), as after `getcontext().prec = prec`.
    pub fn checked_div_in(self, other: Self, prec: u32) -> Result<Self, DecimalError> {
        let prec = prec.clamp(1, PRECISION);
        if other.is_zero() {
            return Err(if self.is_zero() {
                DecimalError::Undefined
            } else {
                DecimalError::DivisionByZero
            });
        }
        let neg = self.neg != other.neg;
        let ideal = self.exp - other.exp;
        if self.is_zero() {
            return Ok(fix_in(neg, BigUint::ZERO, ideal, prec));
        }
        let shift =
            digits_u128(other.coef) as i32 - digits_u128(self.coef) as i32 + prec as i32 + 1;
        let mut exp = ideal - shift;
        let (a, b) = if shift >= 0 {
            (scaled(self.coef, shift), BigUint::from(other.coef))
        } else {
            (BigUint::from(self.coef), scaled(other.coef, -shift))
        };
        let mut q = &a / &b;
        let r = &a % &b;
        if r != BigUint::ZERO {
            // Inexact: make sure rounding sees that something was dropped.
            if (&q % 5u32) == BigUint::ZERO {
                q += 1u32;
            }
        } else {
            // Exact: get as close to the ideal exponent as possible.
            let ten = BigUint::from(10u32);
            while exp < ideal && (&q % &ten) == BigUint::ZERO {
                q /= &ten;
                exp += 1;
            }
        }
        Ok(fix_in(neg, q, exp, prec))
    }

    /// Same sign, coefficient and exponent: `4.50` is not `4.5`.
    pub fn same_repr(self, other: Self) -> bool {
        (self.neg, self.coef, self.exp) == (other.neg, other.coef, other.exp)
    }

    /// Number of digits in the coefficient (`as_tuple().digits`); 1 for zero.
    pub fn digit_count(self) -> u32 {
        digits_u128(self.coef)
    }

    /// `x.scaleb(n)`: the exponent moved by `n`, then rounded.
    pub fn scaleb(self, n: i32) -> Self {
        fix_u128(self.neg, self.coef, self.exp + n)
    }

    /// `x.normalize()`: rounded, then trailing zeros stripped. Zero becomes
    /// `0` (keeping its sign).
    pub fn normalize(self) -> Self {
        let d = fix_u128(self.neg, self.coef, self.exp);
        if d.coef == 0 {
            return Decimal {
                neg: d.neg,
                coef: 0,
                exp: 0,
            };
        }
        let (mut coef, mut exp) = (d.coef, d.exp);
        while coef % 10 == 0 {
            coef /= 10;
            exp += 1;
        }
        Decimal {
            neg: d.neg,
            coef,
            exp,
        }
    }

    /// `x.quantize(q)`: `x` rounded half even to `q`'s exponent. Fails, as
    /// Python raises `InvalidOperation`, when the result needs more than 28 digits.
    pub fn quantize(self, q: Self) -> Result<Self, DecimalError> {
        let exp = q.exp;
        if self.coef == 0 {
            return Ok(Decimal {
                neg: self.neg,
                coef: 0,
                exp,
            });
        }
        let adjusted = self.exp + digits_u128(self.coef) as i32 - 1;
        if adjusted - exp + 1 > PRECISION as i32 {
            return Err(DecimalError::Undefined);
        }
        let coef = if self.exp >= exp {
            scaled(self.coef, self.exp - exp)
        } else {
            let p = BigUint::from(10u32).pow((exp - self.exp) as u32);
            let c = BigUint::from(self.coef);
            let (mut q, r) = (&c / &p, &c % &p);
            let twice = &r * 2u32;
            let up = match twice.cmp(&p) {
                Ordering::Greater => true,
                Ordering::Less => false,
                Ordering::Equal => (&q % 2u32) == BigUint::from(1u32),
            };
            if up {
                q += 1u32;
            }
            q
        };
        if digits(&coef) > PRECISION {
            return Err(DecimalError::Undefined);
        }
        Ok(fix(self.neg, coef, exp))
    }

    /// Numeric comparison; `4.50 == 4.5` here even though the values differ.
    pub fn cmp_value(self, other: Self) -> Ordering {
        if self.is_zero() && other.is_zero() {
            return Ordering::Equal;
        }
        let sign = |d: Self| {
            if d.is_zero() {
                0
            } else if d.neg {
                -1
            } else {
                1
            }
        };
        let (sa, sb) = (sign(self), sign(other));
        if sa != sb {
            return sa.cmp(&sb);
        }
        let exp = self.exp.min(other.exp);
        let mag = match (
            scaled_u128(self.coef, self.exp - exp),
            scaled_u128(other.coef, other.exp - exp),
        ) {
            (Some(a), Some(b)) => a.cmp(&b),
            _ => scaled(self.coef, self.exp - exp).cmp(&scaled(other.coef, other.exp - exp)),
        };
        if sa < 0 { mag.reverse() } else { mag }
    }
}

thread_local! {
    static EXACT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with `==` on decimals comparing representations ([`Decimal::same_repr`]) on this thread, so a
/// derived `==` on anything holding decimals tells whether the two are written alike: `4.50 != 4.5` inside.
/// Ordering and hashing stay numeric.
pub fn exactly<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            EXACT.with(|e| e.set(self.0));
        }
    }
    let _restore = Restore(EXACT.with(|e| e.replace(true)));
    f()
}

impl PartialEq for Decimal {
    fn eq(&self, other: &Self) -> bool {
        if EXACT.with(std::cell::Cell::get) {
            self.same_repr(*other)
        } else {
            self.cmp_value(*other) == Ordering::Equal
        }
    }
}

impl Eq for Decimal {}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Decimal {
    fn cmp(&self, other: &Self) -> Ordering {
        self.cmp_value(*other)
    }
}

impl std::hash::Hash for Decimal {
    /// Consistent with numeric `==`: equal values hash alike.
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        if self.coef == 0 {
            0u8.hash(state);
            return;
        }
        let (mut coef, mut exp) = (self.coef, self.exp);
        while coef % 10 == 0 {
            coef /= 10;
            exp += 1;
        }
        (self.neg, coef, exp).hash(state);
    }
}

fn scaled(coef: u128, by: i32) -> BigUint {
    debug_assert!(by >= 0);
    BigUint::from(coef) * BigUint::from(10u32).pow(by as u32)
}

/// `coef × 10^by`, if it fits a `u128`.
fn scaled_u128(coef: u128, by: i32) -> Option<u128> {
    10u128
        .checked_pow(by as u32)
        .and_then(|p| coef.checked_mul(p))
}

fn digits_u128(c: u128) -> u32 {
    if c == 0 { 1 } else { c.ilog10() + 1 }
}

fn digits(c: &BigUint) -> u32 {
    if *c == BigUint::ZERO {
        1
    } else {
        c.to_string().len() as u32
    }
}

/// Round `coef × 10^exp` to [`PRECISION`] digits, half even (Python's `_fix`,
/// without exponent limits, which no ledger reaches).
fn fix(neg: bool, coef: BigUint, exp: i32) -> Decimal {
    fix_in(neg, coef, exp, PRECISION)
}

/// [`fix`] to `prec` significant digits.
fn fix_in(neg: bool, coef: BigUint, exp: i32, prec: u32) -> Decimal {
    if let Ok(c) = u128::try_from(&coef) {
        return fix_u128_in(neg, c, exp, prec);
    }
    let drop = digits(&coef) - prec;
    let p = BigUint::from(10u32).pow(drop);
    let (q, r) = (&coef / &p, &coef % &p);
    let half = &p / 2u32;
    let up = match r.cmp(&half) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => q.bit(0),
    };
    let q = u128::try_from(q).expect("28 digits fit in u128");
    carry(neg, q + u128::from(up), exp + drop as i32, prec)
}

/// [`fix`] for a coefficient that fits a `u128`: no allocation.
fn fix_u128(neg: bool, coef: u128, exp: i32) -> Decimal {
    fix_u128_in(neg, coef, exp, PRECISION)
}

fn fix_u128_in(neg: bool, coef: u128, exp: i32, prec: u32) -> Decimal {
    let d = digits_u128(coef);
    if d <= prec {
        return Decimal { neg, coef, exp };
    }
    let drop = d - prec;
    let p = 10u128.pow(drop);
    let (q, r) = (coef / p, coef % p);
    let up = match r.cmp(&(p / 2)) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => q % 2 == 1,
    };
    carry(neg, q + u128::from(up), exp + drop as i32, prec)
}

/// A rounded-up coefficient that reached 10^prec loses a digit.
fn carry(neg: bool, coef: u128, exp: i32, prec: u32) -> Decimal {
    if coef == 10u128.pow(prec) {
        Decimal {
            neg,
            coef: coef / 10,
            exp: exp + 1,
        }
    } else {
        Decimal { neg, coef, exp }
    }
}

/// `-x`. Like Python, zero loses its sign and the result is rounded.
impl std::ops::Neg for Decimal {
    type Output = Decimal;

    fn neg(self) -> Self {
        let neg = !self.is_zero() && !self.neg;
        fix_u128(neg, self.coef, self.exp)
    }
}

/// Python's `x + y`: exact, then rounded to 28 digits.
impl std::ops::Add for Decimal {
    type Output = Decimal;

    fn add(self, other: Self) -> Self {
        let exp = self.exp.min(other.exp);
        if let (Some(a), Some(b)) = (
            scaled_u128(self.coef, self.exp - exp),
            scaled_u128(other.coef, other.exp - exp),
        ) {
            if self.neg != other.neg {
                return match a.cmp(&b) {
                    Ordering::Equal => fix_u128(false, 0, exp),
                    Ordering::Greater => fix_u128(self.neg, a - b, exp),
                    Ordering::Less => fix_u128(other.neg, b - a, exp),
                };
            }
            if let Some(sum) = a.checked_add(b) {
                return fix_u128(self.neg, sum, exp);
            }
        }
        let a = scaled(self.coef, self.exp - exp);
        let b = scaled(other.coef, other.exp - exp);
        if self.neg == other.neg {
            // Both zero: negative only if both are.
            return fix(self.neg, a + b, exp);
        }
        match a.cmp(&b) {
            Ordering::Equal => fix(false, BigUint::ZERO, exp),
            Ordering::Greater => fix(self.neg, a - b, exp),
            Ordering::Less => fix(other.neg, b - a, exp),
        }
    }
}

impl std::ops::Sub for Decimal {
    type Output = Decimal;

    fn sub(self, other: Self) -> Self {
        // Flipping the sign directly, not through `-`, keeps the operand
        // exact, as Python's subtraction does.
        self + Self {
            neg: !other.neg,
            ..other
        }
    }
}

impl std::ops::Mul for Decimal {
    type Output = Decimal;

    fn mul(self, other: Self) -> Self {
        let (neg, exp) = (self.neg != other.neg, self.exp + other.exp);
        match self.coef.checked_mul(other.coef) {
            Some(c) => fix_u128(neg, c, exp),
            None => fix(
                neg,
                BigUint::from(self.coef) * BigUint::from(other.coef),
                exp,
            ),
        }
    }
}

/// Python's `str(Decimal)`: positional unless the exponent is positive or
/// the number is smaller than 1E-6, then scientific (`1E-7`, `2E+1`).
impl Decimal {
    /// `x * Decimal(f)`: the float's exact binary value times `x`, rounded
    /// once. `None` for an infinite or NaN `f`.
    pub fn mul_f64(self, f: f64) -> Option<Self> {
        if !f.is_finite() {
            return None;
        }
        let bits = f.to_bits();
        let neg = (bits >> 63) == 1;
        let exp_bits = ((bits >> 52) & 0x7ff) as i32;
        let frac = bits & ((1u64 << 52) - 1);
        let (mut mantissa, mut e2) = if exp_bits == 0 {
            (frac, -1074)
        } else {
            (frac | (1u64 << 52), exp_bits - 1075)
        };
        // As `float.as_integer_ratio()`: the numerator odd, zero as 0.
        if mantissa == 0 {
            e2 = 0;
        } else {
            let tz = mantissa.trailing_zeros();
            mantissa >>= tz;
            e2 += tz as i32;
        }
        // f = mantissa * 2^e2 = mantissa * 5^-e2 * 10^e2 when e2 < 0.
        let (coef, exp) = if e2 >= 0 {
            (BigUint::from(mantissa) << (e2 as usize), 0)
        } else {
            (
                BigUint::from(mantissa) * BigUint::from(5u32).pow((-e2) as u32),
                e2,
            )
        };
        Some(fix(
            self.neg != neg,
            coef * BigUint::from(self.coef),
            self.exp + exp,
        ))
    }

    /// `format(x, "f")`: fixed point, never an exponent. This is how
    /// Beancount's default display formatter writes numbers into text.
    pub fn to_fixed(self) -> String {
        let mut out = String::new();
        if self.neg {
            out.push('-');
        }
        let c = self.coef.to_string();
        if self.exp >= 0 {
            out.push_str(&c);
            if self.coef != 0 {
                out.extend(std::iter::repeat_n('0', self.exp as usize));
            }
        } else {
            let frac = (-self.exp) as usize;
            if c.len() > frac {
                out.push_str(&c[..c.len() - frac]);
                out.push('.');
                out.push_str(&c[c.len() - frac..]);
            } else {
                out.push_str("0.");
                out.extend(std::iter::repeat_n('0', frac - c.len()));
                out.push_str(&c);
            }
        }
        out
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let c = self.coef.to_string();
        let n = c.len() as i64;
        let exp = i64::from(self.exp);
        let adjusted = exp + n - 1;
        let sign = if self.neg { "-" } else { "" };
        if exp <= 0 && adjusted >= -6 {
            if exp == 0 {
                write!(f, "{sign}{c}")
            } else if n > -exp {
                let (i, frac) = c.split_at((n + exp) as usize);
                write!(f, "{sign}{i}.{frac}")
            } else {
                write!(f, "{sign}0.{}{c}", "0".repeat((-exp - n) as usize))
            }
        } else {
            let (first, rest) = c.split_at(1);
            let dot = if rest.is_empty() {
                String::new()
            } else {
                format!(".{rest}")
            };
            let plus = if adjusted >= 0 { "+" } else { "" };
            write!(f, "{sign}{first}{dot}E{plus}{adjusted}")
        }
    }
}

impl fmt::Debug for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Decimal('{self}')")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn division_in_a_smaller_context() {
        // `getcontext().prec = p; str(Decimal(a) / Decimal(b))` in Python
        for (a, b, p, want) in [
            ("1", "3", 5, "0.33333"),
            ("2", "3", 5, "0.66667"),
            ("1.0905", "0.85642", 5, "1.2733"),
            ("162.47", "1.0905", 7, "148.9867"),
            ("9999.95", "1", 5, "10000"),
            ("1", "7", 1, "0.1"),
            ("7.4581", "0.86125", 6, "8.65962"),
        ] {
            let d = |t| super::Decimal::from_literal(t).unwrap();
            assert_eq!(
                d(a).checked_div_in(d(b), p).unwrap().to_string(),
                want,
                "{a} / {b} at {p}"
            );
        }
    }

    use super::*;

    fn d(s: &str) -> Decimal {
        Decimal::from_literal(s).unwrap()
    }

    #[test]
    fn exactly_compares_as_written_and_only_inside() {
        assert_eq!(d("4.50"), d("4.5"));
        assert!(exactly(|| d("4.50") != d("4.5") && d("4.50") == d("4.50")));
        assert!(exactly(|| vec![Some(d("1.0"))] != vec![Some(d("1"))]));
        assert_eq!(d("4.50"), d("4.5"));
        // restored after a panic inside too
        let _ = std::panic::catch_unwind(|| exactly(|| panic!("inside")));
        assert_eq!(d("1.0"), d("1"));
    }

    #[test]
    fn literals_keep_their_scale() {
        assert_eq!(d("4.50").to_string(), "4.50");
        assert_eq!(d("1,234.5").to_string(), "1234.5");
        assert_eq!(d("007").to_string(), "7");
        assert_eq!(d("10.").to_string(), "10");
        assert_eq!(d("0.0000001").to_string(), "1E-7");
        assert_eq!(d("0.000001").to_string(), "0.000001");
        assert_eq!(d("0.00").to_string(), "0.00");
        assert!(Decimal::from_literal(&"9".repeat(39)).is_none());
    }

    #[test]
    fn python_strings() {
        let p = |s: &str| Decimal::from_python_str(s).map(|d| d.to_string());
        assert_eq!(p("1e-3").as_deref(), Some("0.001"));
        assert_eq!(p("1E2").as_deref(), Some("1E+2"));
        assert_eq!(p("1_000").as_deref(), Some("1000"));
        assert_eq!(p(".5").as_deref(), Some("0.5"));
        assert_eq!(p("5.").as_deref(), Some("5"));
        assert_eq!(p("-0.0").as_deref(), Some("-0.0"));
        assert_eq!(p("+1").as_deref(), Some("1"));
        assert_eq!(p("1e+0").as_deref(), Some("1"));
        assert_eq!(p("abc"), None);
        assert_eq!(p("."), None);
        // CPython's `_decimal` drops every underscore and reads any decimal digit
        assert_eq!(p("1__0").as_deref(), Some("10"));
        assert_eq!(p("_1_").as_deref(), Some("1"));
        assert_eq!(p("1e_1").as_deref(), Some("1E+1"));
        assert_eq!(p("-１４４９.３３").as_deref(), Some("-1449.33"));
        assert_eq!(p("\x1c٣.٥\u{85}").as_deref(), Some("3.5"));
        assert_eq!(p("\u{a0}-1.5").as_deref(), Some("-1.5"));
        assert_eq!(p("-\u{a0}1"), None);
        assert_eq!(p("1 0"), None);
        assert_eq!(p("¹"), None);
        assert_eq!(p("1\x00"), None);
    }

    #[test]
    fn arithmetic_matches_python() {
        assert_eq!((-d("0.00")).to_string(), "0.00");
        assert_eq!(
            (-d("1.23456789012345678901234567890123")).to_string(),
            "-1.234567890123456789012345679"
        );
        assert_eq!(d("10").checked_div(d("0.5")).unwrap().to_string(), "2E+1");
        assert_eq!(
            d("1.0").checked_div(d("3")).unwrap().to_string(),
            "0.3333333333333333333333333333"
        );
        assert_eq!((d("1.10") + d("2.2")).to_string(), "3.30");
        assert_eq!((d("1.5") - d("1.50")).to_string(), "0.00");
        assert_eq!(d("0").checked_div(d("0")), Err(DecimalError::Undefined));
        assert_eq!(
            d("1").checked_div(d("0")),
            Err(DecimalError::DivisionByZero)
        );
        assert_eq!(d("4.50").cmp_value(d("4.5")), Ordering::Equal);
    }
}
