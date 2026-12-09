use std::{
    cmp::Ordering,
    ops::{Add, Div, Mul, Neg, Sub},
};

pub const INEXACT: u32 = 1;
pub const UNDERFLOW: u32 = 1 << 1;
pub const OVERFLOW: u32 = 1 << 2;
pub const DIVISION: u32 = 1 << 3;
pub const INVALID: u32 = 1 << 4;
pub const UNIMPLEMENTED: u32 = 1 << 5;

const NEAREST: u32 = 0;
const ZERO: u32 = 1;
const UP: u32 = 2;
const DOWN: u32 = 3;
const SIGNALING_COMPARE: u32 = 8;
const LONG_LIMIT: f64 = 9_007_199_254_740_992.0;
const LONG_SOURCE_LIMIT: i64 = 1 << 55;

pub type Outcome = Result<(u64, u32), u32>;

pub trait Float:
    Copy
    + PartialOrd
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
{
    const SINGLE: bool;
    const ZERO: Self;
    const MIN_NORMAL: Self;
    const MAX: Self;
    const INFINITY: Self;
    const DEFAULT_NAN: u64;
    const QUIET: u64;

    fn from_registers(word: u32, double: u64) -> Self;
    fn to_register(self) -> u64;
    fn is_nan(self) -> bool;
    fn is_infinite(self) -> bool;
    fn is_subnormal(self) -> bool;
    fn is_sign_negative(self) -> bool;
    fn next_up(self) -> Self;
    fn next_down(self) -> Self;
    fn sqrt(self) -> Self;
    fn abs(self) -> Self;
    fn to_f64(self) -> f64;
    fn from_f64(value: f64) -> Self;
    fn product_error(a: Self, b: Self, product: Self) -> Ordering;
    fn quotient_error(a: Self, b: Self, quotient: Self) -> Ordering;
    fn root_error(a: Self, root: Self) -> Ordering;

    fn is_signaling(self) -> bool {
        self.is_nan() && self.to_register() & Self::QUIET != 0
    }
}

impl Float for f32 {
    const SINGLE: bool = true;
    const ZERO: Self = 0.0;
    const MIN_NORMAL: Self = f32::MIN_POSITIVE;
    const MAX: Self = f32::MAX;
    const INFINITY: Self = f32::INFINITY;
    const DEFAULT_NAN: u64 = 0x7FBF_FFFF;
    const QUIET: u64 = 1 << 22;

    fn from_registers(word: u32, _: u64) -> Self {
        f32::from_bits(word)
    }

    fn to_register(self) -> u64 {
        u64::from(self.to_bits())
    }

    fn is_nan(self) -> bool {
        f32::is_nan(self)
    }

    fn is_infinite(self) -> bool {
        f32::is_infinite(self)
    }

    fn is_subnormal(self) -> bool {
        f32::is_subnormal(self)
    }

    fn is_sign_negative(self) -> bool {
        f32::is_sign_negative(self)
    }

    fn next_up(self) -> Self {
        f32::next_up(self)
    }

    fn next_down(self) -> Self {
        f32::next_down(self)
    }

    fn sqrt(self) -> Self {
        f32::sqrt(self)
    }

    fn abs(self) -> Self {
        f32::abs(self)
    }

    fn to_f64(self) -> f64 {
        f64::from(self)
    }

    fn from_f64(value: f64) -> Self {
        value as f32
    }

    fn product_error(a: Self, b: Self, product: Self) -> Ordering {
        compare(f64::from(a) * f64::from(b), f64::from(product))
    }

    fn quotient_error(a: Self, b: Self, quotient: Self) -> Ordering {
        let residual = f64::from(quotient) * f64::from(b) - f64::from(a);
        oriented(compare(0.0, residual), b < 0.0)
    }

    fn root_error(a: Self, root: Self) -> Ordering {
        compare(f64::from(a), f64::from(root) * f64::from(root))
    }
}

impl Float for f64 {
    const SINGLE: bool = false;
    const ZERO: Self = 0.0;
    const MIN_NORMAL: Self = f64::MIN_POSITIVE;
    const MAX: Self = f64::MAX;
    const INFINITY: Self = f64::INFINITY;
    const DEFAULT_NAN: u64 = 0x7FF7_FFFF_FFFF_FFFF;
    const QUIET: u64 = 1 << 51;

    fn from_registers(_: u32, double: u64) -> Self {
        f64::from_bits(double)
    }

    fn to_register(self) -> u64 {
        self.to_bits()
    }

    fn is_nan(self) -> bool {
        f64::is_nan(self)
    }

    fn is_infinite(self) -> bool {
        f64::is_infinite(self)
    }

    fn is_subnormal(self) -> bool {
        f64::is_subnormal(self)
    }

    fn is_sign_negative(self) -> bool {
        f64::is_sign_negative(self)
    }

    fn next_up(self) -> Self {
        f64::next_up(self)
    }

    fn next_down(self) -> Self {
        f64::next_down(self)
    }

    fn sqrt(self) -> Self {
        f64::sqrt(self)
    }

    fn abs(self) -> Self {
        f64::abs(self)
    }

    fn to_f64(self) -> f64 {
        self
    }

    fn from_f64(value: f64) -> Self {
        value
    }

    fn product_error(a: Self, b: Self, product: Self) -> Ordering {
        compare(a.mul_add(b, -product), 0.0)
    }

    fn quotient_error(a: Self, b: Self, quotient: Self) -> Ordering {
        oriented(compare(0.0, quotient.mul_add(b, -a)), b < 0.0)
    }

    fn root_error(a: Self, root: Self) -> Ordering {
        compare(0.0, root.mul_add(root, -a))
    }
}

fn compare(exact: f64, approximation: f64) -> Ordering {
    exact.partial_cmp(&approximation).unwrap_or(Ordering::Equal)
}

fn oriented(ordering: Ordering, negative: bool) -> Ordering {
    if negative {
        ordering.reverse()
    } else {
        ordering
    }
}

fn finite<F: Float>(values: &[F]) -> bool {
    values
        .iter()
        .all(|value| !value.is_nan() && !value.is_infinite())
}

pub fn check<F: Float>(values: &[F]) -> Result<(), u32> {
    if values
        .iter()
        .any(|value| value.is_subnormal() || value.is_signaling())
    {
        return Err(UNIMPLEMENTED);
    }
    Ok(())
}

fn round<F: Float>(nearest: F, exact: Ordering, mode: u32) -> F {
    match (mode, exact) {
        (ZERO, Ordering::Greater) if nearest < F::ZERO => nearest.next_up(),
        (ZERO, Ordering::Less) if nearest > F::ZERO => nearest.next_down(),
        (UP, Ordering::Greater) => nearest.next_up(),
        (DOWN, Ordering::Less) => nearest.next_down(),
        _ => nearest,
    }
}

fn overflowed<F: Float>(negative: bool, mode: u32) -> F {
    let magnitude = match (mode, negative) {
        (NEAREST, _) | (UP, false) | (DOWN, true) => F::INFINITY,
        _ => F::MAX,
    };
    if negative { -magnitude } else { magnitude }
}

fn flushed<F: Float>(negative: bool, mode: u32) -> F {
    match (mode, negative) {
        (UP, false) => F::MIN_NORMAL,
        (DOWN, true) => -F::MIN_NORMAL,
        (_, true) => -F::ZERO,
        _ => F::ZERO,
    }
}

pub fn finish<F: Float>(
    nearest: F,
    exact: Ordering,
    finite: bool,
    mode: u32,
    flush: bool,
) -> Outcome {
    if nearest.is_nan() {
        return Ok((F::DEFAULT_NAN, INVALID));
    }
    let mut cause = if exact == Ordering::Equal { 0 } else { INEXACT };
    let mut value = if finite && nearest.is_infinite() {
        overflowed(nearest.is_sign_negative(), mode)
    } else {
        round(nearest, exact, mode)
    };
    if finite && (nearest.is_infinite() || value.is_infinite()) {
        cause |= OVERFLOW | INEXACT;
    }
    let vanished = value == F::ZERO && exact != Ordering::Equal;
    if value.is_subnormal() || vanished {
        if !flush {
            return Err(cause | UNDERFLOW | UNIMPLEMENTED);
        }
        cause |= UNDERFLOW | INEXACT;
        value = flushed(nearest.is_sign_negative(), mode);
    }
    Ok((value.to_register(), cause))
}

pub fn add<F: Float>(a: F, b: F, mode: u32, flush: bool) -> Outcome {
    check(&[a, b])?;
    let sum = a + b;
    let exact = if finite(&[sum]) {
        let virtual_b = sum - a;
        let error = (a - (sum - virtual_b)) + (b - virtual_b);
        error.partial_cmp(&F::ZERO).unwrap_or(Ordering::Equal)
    } else {
        Ordering::Equal
    };
    finish(sum, exact, finite(&[a, b]), mode, flush)
}

pub fn multiply<F: Float>(a: F, b: F, mode: u32, flush: bool) -> Outcome {
    check(&[a, b])?;
    let product = a * b;
    let exact = if finite(&[product]) {
        F::product_error(a, b, product)
    } else {
        Ordering::Equal
    };
    finish(product, exact, finite(&[a, b]), mode, flush)
}

pub fn divide<F: Float>(a: F, b: F, mode: u32, flush: bool) -> Outcome {
    check(&[a, b])?;
    if b == F::ZERO && a != F::ZERO && finite(&[a]) {
        let negative = a.is_sign_negative() != b.is_sign_negative();
        let infinity = if negative { -F::INFINITY } else { F::INFINITY };
        return Ok((infinity.to_register(), DIVISION));
    }
    let quotient = a / b;
    let exact = if finite(&[quotient]) && quotient != F::ZERO {
        F::quotient_error(a, b, quotient)
    } else {
        Ordering::Equal
    };
    finish(quotient, exact, finite(&[a, b]), mode, flush)
}

pub fn square_root<F: Float>(a: F, mode: u32, flush: bool) -> Outcome {
    check(&[a])?;
    let root = a.sqrt();
    let exact = if finite(&[root]) {
        F::root_error(a, root)
    } else {
        Ordering::Equal
    };
    finish(root, exact, finite(&[a]), mode, flush)
}

pub fn exact<F: Float>(a: F, value: F, mode: u32, flush: bool) -> Outcome {
    check(&[a])?;
    finish(value, Ordering::Equal, finite(&[a]), mode, flush)
}

pub fn convert<F: Float, T: Float>(a: F, mode: u32, flush: bool) -> Outcome {
    check(&[a])?;
    let wide = a.to_f64();
    let nearest = T::from_f64(wide);
    let exact = if finite(&[nearest]) {
        compare(wide, nearest.to_f64())
    } else {
        Ordering::Equal
    };
    finish(nearest, exact, finite(&[a]), mode, flush)
}

pub fn from_integer<T: Float>(value: i64, long: bool, mode: u32) -> Outcome {
    if long && !(-LONG_SOURCE_LIMIT..LONG_SOURCE_LIMIT).contains(&value) {
        return Err(UNIMPLEMENTED);
    }
    let nearest = T::from_f64(value as f64);
    let exact = i128::from(value).cmp(&(nearest.to_f64() as i128));
    finish(nearest, exact, true, mode, false)
}

pub fn to_integer<F: Float>(a: F, mode: u32, long: bool) -> Outcome {
    check(&[a])?;
    if !finite(&[a]) {
        return Err(UNIMPLEMENTED);
    }
    let value = a.to_f64();
    let rounded = match mode {
        NEAREST => value.round_ties_even(),
        ZERO => value.trunc(),
        UP => value.ceil(),
        _ => value.floor(),
    };
    let cause = if rounded == value { 0 } else { INEXACT };
    let bits = if long {
        if rounded.abs() >= LONG_LIMIT {
            return Err(UNIMPLEMENTED);
        }
        rounded as i64 as u64
    } else {
        if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&rounded) {
            return Err(UNIMPLEMENTED);
        }
        u64::from(rounded as i32 as u32)
    };
    Ok((bits, cause))
}

pub fn compare_values<F: Float>(a: F, b: F, condition: u32) -> (bool, u32) {
    let unordered = a.is_nan() || b.is_nan();
    let signals = condition & SIGNALING_COMPARE != 0 || a.is_signaling() || b.is_signaling();
    let cause = if unordered && signals { INVALID } else { 0 };
    let result = if unordered {
        condition & 1 != 0
    } else {
        (a < b && condition & 4 != 0) || (a == b && condition & 2 != 0)
    };
    (result, cause)
}

#[cfg(test)]
mod tests;
