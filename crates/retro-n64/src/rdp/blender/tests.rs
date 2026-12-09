use super::*;

#[test]
fn divides_like_the_hardware_divider() {
    assert_eq!(divide(0x7F8, 8), 0xFF);
    assert_eq!(divide(0x400, 8), 0x80);
    assert_eq!(divide(0x3FC, 4), 0xFF);
    assert_eq!(divide(0x7F8, 0xF), 0xAA);
    assert_eq!(divide(0x7FF, 0), 0);
}

#[test]
fn blends_with_the_alpha_factors() {
    let factors = Factors {
        first: 0xFF,
        second: 0,
        memory: false,
    };
    let first = [0xFF, 0x80, 0];
    let second = [0, 0, 0xFF];

    assert_eq!(
        blend(first, second, factors, Shift::default(), false),
        [247, 124, 7]
    );
    assert_eq!(
        blend(first, second, factors, Shift::default(), true),
        [247, 124, 7]
    );
}

#[test]
fn shifts_the_factors_when_blending_with_memory_coverage() {
    let factors = Factors {
        first: 0x80,
        second: 0xFF,
        memory: true,
    };
    let shift = Shift {
        first: 1,
        second: 2,
    };

    assert_eq!(
        blend([0xFF, 0x80, 0], [0, 0, 0xFF], factors, shift, true),
        [127, 64, 127]
    );
}
