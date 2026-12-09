use super::*;

const SIGNALING_SINGLE: u32 = 0x7FC0_0000;
const QUIET_SINGLE: u32 = 0x7FBF_FFFF;
const SIGNALING_DOUBLE: u64 = 0x7FF8_0000_0000_0000;

fn single(outcome: Outcome) -> (f32, u32) {
    let (bits, cause) = outcome.unwrap();
    (f32::from_bits(bits as u32), cause)
}

fn double(outcome: Outcome) -> (f64, u32) {
    let (bits, cause) = outcome.unwrap();
    (f64::from_bits(bits), cause)
}

#[test]
fn rejects_denormal_and_signaling_operands() {
    assert_eq!(check(&[1.0_f32, f32::INFINITY]), Ok(()));
    assert_eq!(check(&[f32::from_bits(QUIET_SINGLE)]), Ok(()));
    assert_eq!(check(&[f32::from_bits(1)]), Err(UNIMPLEMENTED));
    assert_eq!(
        check(&[f32::from_bits(SIGNALING_SINGLE)]),
        Err(UNIMPLEMENTED)
    );
    assert_eq!(check(&[f64::from_bits(1)]), Err(UNIMPLEMENTED));
    assert_eq!(
        check(&[f64::from_bits(SIGNALING_DOUBLE)]),
        Err(UNIMPLEMENTED)
    );
    assert_eq!(check(&[f64::from_bits(f64::DEFAULT_NAN)]), Ok(()));
}

#[test]
fn rounds_sums_in_every_mode() {
    let half = 2.0_f32.powi(-24);
    let quarter = 2.0_f32.powi(-25);
    for (a, b, mode, expected) in [
        (1.0, half, NEAREST, 1.0),
        (1.0, half, ZERO, 1.0),
        (1.0, half, UP, 1.0_f32.next_up()),
        (1.0, half, DOWN, 1.0),
        (-1.0, -half, DOWN, (-1.0_f32).next_down()),
        (-1.0, -half, ZERO, -1.0),
        (-1.0, quarter, ZERO, (-1.0_f32).next_up()),
        (1.0, -quarter, ZERO, 1.0_f32.next_down()),
    ] {
        assert_eq!(
            single(add(a, b, mode, false)),
            (expected, INEXACT),
            "{a} {b} {mode}"
        );
    }
    assert_eq!(single(add(1.0_f32, 2.0, NEAREST, false)), (3.0, 0));
    assert_eq!(
        double(add(1.0, 2.0_f64.powi(-53), UP, false)),
        (1.0_f64.next_up(), INEXACT)
    );
    assert_eq!(
        double(add(-1.0, -(2.0_f64.powi(-53)), DOWN, false)),
        ((-1.0_f64).next_down(), INEXACT)
    );
}

#[test]
fn overflows_to_infinity_or_the_largest_value() {
    for (sign, mode, expected) in [
        (1.0, NEAREST, f32::INFINITY),
        (1.0, ZERO, f32::MAX),
        (1.0, UP, f32::INFINITY),
        (1.0, DOWN, f32::MAX),
        (-1.0, UP, -f32::MAX),
        (-1.0, DOWN, f32::NEG_INFINITY),
    ] {
        let value = sign * f32::MAX;

        assert_eq!(
            single(add(value, value, mode, false)),
            (expected, OVERFLOW | INEXACT)
        );
    }
    assert_eq!(
        single(add(f32::MAX, 1.0, UP, false)),
        (f32::INFINITY, OVERFLOW | INEXACT)
    );
    assert_eq!(
        double(multiply(f64::MAX, 2.0, NEAREST, false)),
        (f64::INFINITY, OVERFLOW | INEXACT)
    );
}

#[test]
fn keeps_infinities_and_invalidates_undefined_results() {
    assert_eq!(
        single(add(f32::INFINITY, 1.0, UP, false)),
        (f32::INFINITY, 0)
    );
    assert_eq!(
        add(f32::INFINITY, f32::NEG_INFINITY, NEAREST, false),
        Ok((u64::from(QUIET_SINGLE), INVALID))
    );
    assert_eq!(
        multiply(f64::INFINITY, 0.0, NEAREST, false),
        Ok((f64::DEFAULT_NAN, INVALID))
    );
    assert_eq!(
        double(multiply(f64::INFINITY, 2.0, NEAREST, false)),
        (f64::INFINITY, 0)
    );
}

#[test]
fn flushes_or_rejects_denormal_results() {
    let tiny = f32::MIN_POSITIVE;

    assert_eq!(
        multiply(tiny, 0.5, NEAREST, false),
        Err(UNDERFLOW | UNIMPLEMENTED)
    );
    assert_eq!(
        multiply(tiny, tiny, NEAREST, false),
        Err(INEXACT | UNDERFLOW | UNIMPLEMENTED)
    );
    for (sign, mode, expected) in [
        (1.0, NEAREST, 0.0),
        (1.0, UP, f32::MIN_POSITIVE),
        (-1.0, NEAREST, -0.0),
        (-1.0, DOWN, -f32::MIN_POSITIVE),
    ] {
        let (value, cause) = single(multiply(sign * tiny, 0.5, mode, true));

        assert_eq!(value.to_bits(), f32::to_bits(expected));
        assert_eq!(cause, UNDERFLOW | INEXACT);
    }
}

#[test]
fn rounds_products() {
    let above = 1.0_f64.next_up();

    assert_eq!(single(multiply(3.0_f32, 5.0, NEAREST, false)), (15.0, 0));
    assert_eq!(
        double(multiply(above, above, NEAREST, false)),
        (1.0 + 2.0_f64.powi(-51), INEXACT)
    );
    assert_eq!(
        double(multiply(above, above, UP, false)),
        ((1.0 + 2.0_f64.powi(-51)).next_up(), INEXACT)
    );
    let third = 1.0_f32 / 3.0;
    assert_eq!(
        single(multiply(third, 3.0, UP, false)),
        (1.0_f32.next_up(), INEXACT)
    );
}

#[test]
fn divides_by_zero() {
    assert_eq!(
        single(divide(1.0_f32, 0.0, NEAREST, false)),
        (f32::INFINITY, DIVISION)
    );
    assert_eq!(
        single(divide(-1.0_f32, 0.0, NEAREST, false)),
        (f32::NEG_INFINITY, DIVISION)
    );
    assert_eq!(
        double(divide(1.0, -0.0, NEAREST, false)),
        (f64::NEG_INFINITY, DIVISION)
    );
    assert_eq!(
        divide(0.0_f32, 0.0, NEAREST, false),
        Ok((u64::from(QUIET_SINGLE), INVALID))
    );
    assert_eq!(
        single(divide(f32::INFINITY, 0.0, NEAREST, false)),
        (f32::INFINITY, 0)
    );
}

#[test]
fn rounds_quotients() {
    let third = 1.0_f32 / 3.0;
    let double_third = 1.0_f64 / 3.0;

    assert_eq!(single(divide(6.0_f32, 3.0, NEAREST, false)), (2.0, 0));
    assert_eq!(single(divide(0.0_f32, 5.0, NEAREST, false)), (0.0, 0));
    assert_eq!(single(divide(1.0_f32, 3.0, UP, false)), (third, INEXACT));
    assert_eq!(
        single(divide(1.0_f32, 3.0, DOWN, false)),
        (third.next_down(), INEXACT)
    );
    assert_eq!(
        single(divide(1.0_f32, -3.0, UP, false)),
        ((-third).next_up(), INEXACT)
    );
    assert_eq!(
        double(divide(1.0, 3.0, DOWN, false)),
        (double_third, INEXACT)
    );
    assert_eq!(
        double(divide(1.0, 3.0, UP, false)),
        (double_third.next_up(), INEXACT)
    );
    assert_eq!(
        double(divide(1.0, -3.0, DOWN, false)),
        ((-double_third).next_down(), INEXACT)
    );
}

#[test]
fn rounds_square_roots() {
    let single_root = 2.0_f32.sqrt();
    let double_root = 2.0_f64.sqrt();

    assert_eq!(single(square_root(4.0_f32, NEAREST, false)), (2.0, 0));
    assert_eq!(
        single(square_root(2.0_f32, UP, false)),
        (single_root.next_up(), INEXACT)
    );
    assert_eq!(
        double(square_root(2.0, DOWN, false)),
        (double_root.next_down(), INEXACT)
    );
    assert_eq!(double(square_root(2.0, UP, false)), (double_root, INEXACT));
    assert_eq!(
        square_root(-1.0_f64, NEAREST, false),
        Ok((f64::DEFAULT_NAN, INVALID))
    );
    assert_eq!(
        single(square_root(f32::INFINITY, NEAREST, false)),
        (f32::INFINITY, 0)
    );
}

#[test]
fn takes_absolute_values_and_negations_exactly() {
    assert_eq!(single(exact(-2.0_f32, 2.0, NEAREST, false)), (2.0, 0));
    assert_eq!(
        double(exact(f64::INFINITY, f64::NEG_INFINITY, NEAREST, false)),
        (f64::NEG_INFINITY, 0)
    );
    let nan = f32::from_bits(QUIET_SINGLE);
    assert_eq!(
        exact(nan, -nan, NEAREST, false),
        Ok((u64::from(QUIET_SINGLE), INVALID))
    );
    assert_eq!(
        exact(f32::from_bits(1), f32::from_bits(1), NEAREST, false),
        Err(UNIMPLEMENTED)
    );
}

#[test]
fn converts_between_formats() {
    assert_eq!(single(convert::<f64, f32>(1.5, NEAREST, false)), (1.5, 0));
    assert_eq!(
        single(convert::<f64, f32>(0.1, NEAREST, false)),
        (0.1, INEXACT)
    );
    assert_eq!(
        single(convert::<f64, f32>(0.1, DOWN, false)),
        (0.1_f32.next_down(), INEXACT)
    );
    assert_eq!(
        single(convert::<f64, f32>(1e300, NEAREST, false)),
        (f32::INFINITY, OVERFLOW | INEXACT)
    );
    assert_eq!(
        convert::<f64, f32>(1e-40, NEAREST, false),
        Err(INEXACT | UNDERFLOW | UNIMPLEMENTED)
    );
    assert_eq!(
        single(convert::<f64, f32>(f64::INFINITY, NEAREST, false)),
        (f32::INFINITY, 0)
    );
    assert_eq!(
        double(convert::<f32, f64>(0.1, NEAREST, false)),
        (f64::from(0.1_f32), 0)
    );
    assert_eq!(
        convert::<f32, f64>(f32::from_bits(QUIET_SINGLE), NEAREST, false),
        Ok((f64::DEFAULT_NAN, INVALID))
    );
}

#[test]
fn converts_integers_to_floats() {
    let big = (1 << 24) + 1;

    assert_eq!(single(from_integer::<f32>(-5, false, NEAREST)), (-5.0, 0));
    assert_eq!(
        single(from_integer::<f32>(big, false, NEAREST)),
        (16_777_216.0, INEXACT)
    );
    assert_eq!(
        single(from_integer::<f32>(big, false, UP)),
        (16_777_218.0, INEXACT)
    );
    assert_eq!(
        double(from_integer::<f64>(-(1 << 55), true, NEAREST)),
        (-(2.0_f64.powi(55)), 0)
    );
    assert_eq!(
        double(from_integer::<f64>((1 << 54) + 1, true, NEAREST)),
        (2.0_f64.powi(54), INEXACT)
    );
    assert_eq!(
        from_integer::<f64>(1 << 55, true, NEAREST),
        Err(UNIMPLEMENTED)
    );
}

#[test]
fn converts_floats_to_integers() {
    for (value, mode, expected) in [
        (2.5_f32, NEAREST, 2),
        (3.5, NEAREST, 4),
        (2.5, ZERO, 2),
        (2.5, UP, 3),
        (2.5, DOWN, 2),
        (-2.5, DOWN, -3),
    ] {
        assert_eq!(
            to_integer(value, mode, false),
            Ok((u64::from(expected as u32), INEXACT))
        );
    }
    assert_eq!(to_integer(3.0_f32, NEAREST, false), Ok((3, 0)));
    assert_eq!(
        to_integer(-2.0_f64.powi(31), NEAREST, false),
        Ok((0x8000_0000, 0))
    );
    assert_eq!(
        to_integer(2.0_f32.powi(31), NEAREST, false),
        Err(UNIMPLEMENTED)
    );
    assert_eq!(
        to_integer(-2.0_f64.powi(52), NEAREST, true),
        Ok(((-(1_i64 << 52)) as u64, 0))
    );
    assert_eq!(
        to_integer(2.0_f32.powi(53), NEAREST, true),
        Err(UNIMPLEMENTED)
    );
    assert_eq!(
        to_integer(f32::INFINITY, NEAREST, false),
        Err(UNIMPLEMENTED)
    );
    assert_eq!(
        to_integer(f32::from_bits(QUIET_SINGLE), NEAREST, false),
        Err(UNIMPLEMENTED)
    );
    assert_eq!(
        to_integer(f32::from_bits(1), NEAREST, false),
        Err(UNIMPLEMENTED)
    );
}

#[test]
fn compares_ordered_and_unordered_values() {
    let nan = f32::from_bits(QUIET_SINGLE);
    let signaling = f32::from_bits(SIGNALING_SINGLE);
    for (a, b, condition, expected) in [
        (1.0, 1.0, 0, (false, 0)),
        (1.0, nan, 1, (true, 0)),
        (1.0, nan, 2, (false, 0)),
        (1.0, 1.0, 2, (true, 0)),
        (1.0, 2.0, 4, (true, 0)),
        (2.0, 1.0, 4, (false, 0)),
        (2.0, 2.0, 6, (true, 0)),
        (1.0, nan, 8, (false, INVALID)),
        (nan, 1.0, 9, (true, INVALID)),
        (signaling, 1.0, 0, (false, INVALID)),
        (1.0, 2.0, 8, (false, 0)),
    ] {
        assert_eq!(
            compare_values(a, b, condition),
            expected,
            "{a} {b} {condition}"
        );
    }
}
