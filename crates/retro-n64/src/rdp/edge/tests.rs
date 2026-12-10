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

    let primitive = walk(&setup, &clip(), false);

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

    let primitive = walk(&setup, &clip(), false);

    assert_eq!((primitive.first, primitive.last), (0x400, 8));
}

#[test]
fn ignores_the_subpixel_attribute_correction_in_copy_mode() {
    let mut setup = Setup {
        flip: true,
        low: 16,
        middle: 16,
        major_x: (4 << 16) | 0x8000,
        middle_x: (4 << 16) | 0x8000,
        low_x: (4 << 16) | 0x8000,
        ..Setup::default()
    };
    let flat = walk(&setup, &clip(), false);
    setup.attributes[TEXTURE].dx = 1 << 21;

    let shaded = walk(&setup, &clip(), false);
    let copied = walk(&setup, &clip(), true);

    assert_ne!(shaded.spans[0].values, flat.spans[0].values);
    assert_eq!(copied.spans[0].values, flat.spans[0].values);
}

#[test]
fn swaps_texture_steps_for_flipped_rectangles() {
    let words = [
        (16 << 44) | (8 << 32) | (2 << 24),
        (0x20 << 48) | (0x40 << 32) | (0x400 << 16) | 0x200,
    ];

    let plain = Setup::texture_rectangle(&words, false, false);
    let flipped = Setup::texture_rectangle(&words, false, true);

    assert_eq!(plain.tile, 2);
    assert_eq!(
        plain.attributes[TEXTURE],
        Attribute {
            value: 0x20 << 16,
            dx: 0x400 << 11,
            de: 0,
            dy: 0,
        }
    );
    assert_eq!(
        flipped.attributes[TEXTURE],
        Attribute {
            value: 0x20 << 16,
            dx: 0,
            de: 0x400 << 11,
            dy: 0x400 << 11,
        }
    );
    assert_eq!(
        flipped.attributes[TEXTURE + 1],
        Attribute {
            value: 0x40 << 16,
            dx: 0x200 << 11,
            de: 0,
            dy: 0,
        }
    );
}
