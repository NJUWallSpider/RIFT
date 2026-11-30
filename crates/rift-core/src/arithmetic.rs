use num_bigint::{BigInt, Sign};

#[derive(Default)]
pub(crate) struct CompensatedSum {
    sum: f64,
    correction: f64,
}

impl CompensatedSum {
    pub(crate) fn add(&mut self, value: f64) {
        let next = self.sum + value;
        self.correction += if self.sum.abs() >= value.abs() {
            (self.sum - next) + value
        } else {
            (value - next) + self.sum
        };
        self.sum = next;
    }

    pub(crate) fn value(&self) -> f64 {
        self.sum + self.correction
    }
}

pub(crate) struct Approximation {
    pub(crate) value: f64,
    pub(crate) error: f64,
}

pub(crate) fn approximate_dot(terms: impl Iterator<Item = (f64, f64)>) -> Option<Approximation> {
    let mut sum = CompensatedSum::default();
    let mut magnitude = 0.0;
    let mut count = 0.0;
    for (a, b) in terms {
        let product = a * b;
        sum.add(product);
        magnitude += product.abs();
        count += 1.0;
    }
    let value = sum.value();
    // Bound roundoff using the magnitude of the terms, including the products.
    // Subnormal products also incur an absolute error, even when rounded to zero.
    let scale = (4.0 + 2.0 * count) * f64::EPSILON;
    let error = scale * magnitude + count * f64::MIN_POSITIVE;
    (value.is_finite() && error.is_finite() && scale < 0.01)
        .then_some(Approximation { value, error })
}

// Every finite f64 is an integer times a power of two. The product of the two
// smallest subnormals sets the common exponent for the exact accumulator.
const PRODUCT_EXPONENT: i32 = -2148;

pub(crate) struct ExactSum(BigInt);

pub(crate) fn exact_dot(terms: impl Iterator<Item = (f64, f64)>) -> ExactSum {
    let mut sum = BigInt::ZERO;
    for (a, b) in terms.filter(|&(a, b)| a != 0.0 && b != 0.0) {
        let (am, ae) = parts(a);
        let (bm, be) = parts(b);
        sum +=
            BigInt::from(i128::from(am) * i128::from(bm)) << (ae + be - PRODUCT_EXPONENT) as usize;
    }
    ExactSum(sum)
}

fn parts(value: f64) -> (i64, i32) {
    let bits = value.to_bits();
    let fraction = (bits & ((1 << 52) - 1)) as i64;
    let exponent = ((bits >> 52) & 0x7ff) as i32;
    let (mantissa, exponent) = if exponent == 0 {
        (fraction, -1074)
    } else {
        (fraction | (1 << 52), exponent - 1075)
    };
    if value.is_sign_negative() {
        (-mantissa, exponent)
    } else {
        (mantissa, exponent)
    }
}

fn units(value: f64) -> BigInt {
    let (mantissa, exponent) = parts(value);
    BigInt::from(mantissa) << (exponent - PRODUCT_EXPONENT) as usize
}

impl ExactSum {
    pub(crate) fn violation(&self, bound: f64, upper: bool) -> Self {
        let bound = units(bound);
        let difference = if upper {
            &self.0 - bound
        } else {
            bound - &self.0
        };
        Self(difference.max(BigInt::ZERO))
    }

    pub(crate) fn exceeds(&self, limit: f64) -> bool {
        self.0 > units(limit)
    }

    pub(crate) fn as_f64(&self) -> f64 {
        let magnitude = self.0.magnitude();
        if magnitude.bits() == 0 {
            return 0.0;
        }
        let shift = magnitude.bits().saturating_sub(53).max(1074);
        let mut mantissa = u64::try_from(magnitude >> shift as usize).expect("at most 53 bits");
        // Round to nearest, with ties to even. A lower set bit distinguishes
        // a strict half-unit from a value above the midpoint.
        if magnitude.bit(shift - 1)
            && (mantissa % 2 != 0 || magnitude.trailing_zeros().unwrap_or(shift) < shift - 1)
        {
            mantissa += 1;
        }
        let exponent = PRODUCT_EXPONENT + shift as i32;
        let value = if exponent > 1023 {
            f64::INFINITY
        } else {
            let scale_bits = if exponent < -1022 {
                1_u64 << (exponent + 1074)
            } else {
                ((exponent + 1023) as u64) << 52
            };
            mantissa as f64 * f64::from_bits(scale_bits)
        };
        if self.0.sign() == Sign::Minus {
            -value
        } else {
            value
        }
    }
}
