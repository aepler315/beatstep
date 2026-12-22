//! Exact decimal parsing and rounding for authored numbers (spec 04 sec 6).

use std::fmt;

/// Integer division rounding half away from zero. `den` must be positive.
pub fn round_div(num: i128, den: i128) -> i128 {
    assert!(den > 0, "round_div: den must be positive");
    let a = num.unsigned_abs();
    let d = den as u128;
    let mut q = a / d;
    let r = a % d;
    if 2 * r >= d {
        q += 1;
    }
    if num >= 0 {
        q as i128
    } else {
        -(q as i128)
    }
}

/// `round_div` for i64 inputs (computed in i128, so no intermediate overflow).
pub fn round_div64(num: i64, den: i64) -> i64 {
    round_div(num as i128, den as i128) as i64
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecimalError(pub String);

impl fmt::Display for DecimalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "decimal must be digits with at most 6 fractional digits: {:?}",
            self.0
        )
    }
}
impl std::error::Error for DecimalError {}

/// Parse an authored decimal string (`"8"`, `"-2.5"`, `"0.125"`) into an exact `(numerator, denominator)`.
///
/// Grammar (matches `common.schema.json#/$defs/decimal` and `detcore.py::parse_decimal`):
/// optional sign, one or more digits, optionally `.` and 1..=6 digits. Surrounding ASCII whitespace is ignored.
/// Rejects `"1e3"`, `"8."`, `".5"`, empty, and more than 6 fractional digits (CORE-03).
pub fn parse_decimal(s: &str) -> Result<(i128, i128), DecimalError> {
    let err = || DecimalError(s.to_string());
    let t = s.trim_matches(|c: char| c.is_ascii_whitespace());
    let (neg, body) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let (ip, fp) = match body.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (body, None),
    };
    let digits = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
    if !digits(ip) {
        return Err(err());
    }
    let fp = match fp {
        Some(f) => {
            if !digits(f) || f.len() > 6 {
                return Err(err());
            }
            f
        }
        None => "",
    };
    if ip.len() > 30 {
        return Err(err());
    }
    let den: i128 = 10i128.pow(fp.len() as u32);
    let ipv: i128 = ip.parse().map_err(|_| err())?;
    let fpv: i128 = if fp.is_empty() {
        0
    } else {
        fp.parse().map_err(|_| err())?
    };
    let num = ipv
        .checked_mul(den)
        .and_then(|v| v.checked_add(fpv))
        .ok_or_else(err)?;
    Ok((if neg { -num } else { num }, den))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core03_accepts() {
        assert_eq!(parse_decimal("8").unwrap(), (8, 1));
        assert_eq!(parse_decimal("8.0").unwrap(), (80, 10));
        assert_eq!(parse_decimal("0.000001").unwrap(), (1, 1_000_000));
        assert_eq!(parse_decimal("-3.5").unwrap(), (-35, 10));
        assert_eq!(parse_decimal("+2").unwrap(), (2, 1));
    }

    #[test]
    fn core03_rejects() {
        for bad in [
            "1e3",
            "8.",
            ".5",
            "0.0000001",
            "",
            "-",
            "1.2.3",
            " ",
            "abc",
            "1,5",
        ] {
            assert!(parse_decimal(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn round_div_signs() {
        assert_eq!(round_div(5, 2), 3);
        assert_eq!(round_div(-5, 2), -3);
        assert_eq!(round_div(7, 3), 2);
        assert_eq!(round_div(-7, 3), -2);
        assert_eq!(round_div(1, 3), 0);
    }
}
