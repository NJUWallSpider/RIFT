//! Original decimal inputs and GMP results are never rounded to construct a claim.
use crate::bounds::{Finite, ObjectiveSense};
use num_bigint::BigInt;
pub use num_rational::BigRational as Q;
use num_traits::{Signed, ToPrimitive, Zero};

pub fn decimal(raw: &str) -> Option<Q> {
    if raw.len() > 512 {
        return None;
    }
    let (mantissa, exp) = match raw.split_once(['e', 'E']) {
        None => (raw, 0),
        Some((m, e)) => (m, e.parse::<i32>().ok()?),
    };
    if exp.unsigned_abs() > 1024 {
        return None;
    }
    let digits = mantissa.strip_prefix(['-', '+']).unwrap_or(mantissa);
    let (a, b) = digits.split_once('.').unwrap_or((digits, ""));
    if !a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n = BigInt::parse_bytes(format!("{a}{b}").as_bytes(), 10)?;
    let power = exp - b.len() as i32;
    let factor = BigInt::from(10).pow(power.unsigned_abs());
    let n = if mantissa.starts_with('-') { -n } else { n };
    Some(if power >= 0 {
        Q::from_integer(n * factor)
    } else {
        Q::new(n, factor)
    })
}

pub fn rational(raw: &str) -> Option<Q> {
    if raw.len() > 8192 {
        return None;
    }
    if let Some((a, b)) = raw.split_once('/') {
        let d = b.parse::<BigInt>().ok()?;
        if !d.is_positive() {
            return None;
        }
        Some(Q::new(a.parse().ok()?, d))
    } else if let Ok(n) = raw.parse::<BigInt>() {
        Some(Q::from_integer(n))
    } else {
        decimal(raw)
    }
}
pub fn display(q: &Q) -> Option<Finite> {
    q.to_f64()?.try_into().ok()
}
pub fn native(value: Finite) -> Q {
    decimal(&value.get().to_string()).expect("shortest finite decimal")
}
pub fn normalize(sense: ObjectiveSense, q: Q) -> Q {
    if sense == ObjectiveSense::Maximize {
        -q
    } else {
        q
    }
}
pub fn threshold(p: &Q, eps: &Q) -> Q {
    p - eps * p.abs()
}
pub fn gap(p: &Q, d: &Q) -> Option<Q> {
    if p == d {
        Some(Q::zero())
    } else if d > p || p.is_zero() {
        None
    } else {
        Some((p - d) / p.abs())
    }
}
