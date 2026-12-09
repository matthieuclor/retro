use super::*;

const DECAL: u32 = 3;

fn test(z: u32, stored: u16, hidden: u8) -> Test {
    Test {
        z,
        slope: 0,
        stored,
        hidden,
    }
}

fn outcome(pass: bool, farther: bool) -> Outcome {
    Outcome {
        pass,
        farther,
        coverage: None,
    }
}

#[test]
fn compresses_depth_into_an_exponent_and_mantissa() {
    assert_eq!(
        [0, 0x1234, 0x20000, 0x3F000, MAX].map(compress),
        [0, 0x120, 0x2000, 0xC000, 0xFFFC]
    );
    assert_eq!(
        [0, 0x120, 0x2000, 0xC000, 0xFFFC].map(decompress),
        [0, 0x1200, 0x20000, 0x3F000, MAX]
    );
}

#[test]
fn encodes_slopes_and_finds_their_highest_bit() {
    assert_eq!([0, 1, 0x100, 0xFFFF].map(encode_slope), [0, 0, 8, 15]);
    assert_eq!([0, 0x50].map(highest), [0, 0x40]);
}

#[test]
fn passes_opaque_pixels_in_front_or_over_an_empty_buffer() {
    let stored = compress(0x1000);

    assert_eq!(
        compare(test(0xF90, stored, 0), 0, false, 8),
        outcome(true, true)
    );
    assert_eq!(
        compare(test(0x1100, stored, 0), 0, false, 8),
        outcome(false, true)
    );
    assert_eq!(
        compare(test(0x1100, stored, 0), 0, true, 8),
        outcome(false, true)
    );
    assert_eq!(
        compare(test(0x1100, compress(MAX), 0), 0, true, 8),
        outcome(true, false)
    );
}

#[test]
fn scales_coverage_of_interpenetrating_pixels() {
    let stored = compress(0x1000);

    assert_eq!(
        compare(test(0xF90, stored, 0), 1, true, 8),
        Outcome {
            pass: true,
            farther: true,
            coverage: Some(7),
        }
    );
    assert_eq!(
        compare(test(0xF90, stored, 0), 1, false, 8),
        outcome(true, true)
    );
}

#[test]
fn passes_transparent_pixels_strictly_in_front() {
    let stored = compress(0x1000);

    assert_eq!(
        compare(test(0xF90, stored, 0), 2, false, 8),
        outcome(true, true)
    );
    assert_eq!(
        compare(test(0x1100, stored, 0), 2, false, 8),
        outcome(false, true)
    );
}

#[test]
fn passes_decals_within_the_slope_range() {
    let stored = compress(0x1000);

    assert_eq!(
        compare(test(0xF90, stored, 0), DECAL, false, 8),
        outcome(true, true)
    );
    assert_eq!(
        compare(test(0xE00, stored, 0), DECAL, false, 8),
        outcome(false, false)
    );
    assert_eq!(
        compare(test(0, stored | 3, 3), DECAL, false, 8),
        outcome(true, true)
    );
    assert_eq!(
        compare(test(0x3BFF8, compress(0x3C000), 0), DECAL, false, 8),
        outcome(true, true)
    );
}
