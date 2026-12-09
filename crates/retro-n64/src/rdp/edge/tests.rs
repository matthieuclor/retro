use super::*;

fn clip() -> Clip {
    Clip {
        right: 32,
        bottom: 32,
        ..Clip::default()
    }
}

#[test]
fn normalizes_the_depth_slope() {
    assert_eq!(depth_slope(0, 0), 1);
    assert_eq!(depth_slope(1 << 16, 0), 3);
    assert_eq!(depth_slope(-(5 << 16), 0), 8);
    assert_eq!(depth_slope(0x4000 << 16, 0), 0x8000);
}

#[test]
fn keeps_negative_lows_and_clips_negative_highs() {
    let setup = Setup {
        low: -4,
        middle: -4,
        high: -8,
        ..Setup::default()
    };

    let primitive = walk(&setup, &clip());

    assert_eq!((primitive.first, primitive.last), (0, -1));
}

#[test]
fn clips_lows_and_keeps_highs_beyond_the_coordinate_range() {
    let setup = Setup {
        low: 0x1000,
        middle: 0x1000,
        high: 0x1000,
        ..Setup::default()
    };

    let primitive = walk(&setup, &clip());

    assert_eq!((primitive.first, primitive.last), (0x400, 8));
}
