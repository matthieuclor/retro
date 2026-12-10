use super::*;

fn axis(clamp: bool, mirror: bool, mask: u32, shift: u32) -> Axis {
    Axis {
        clamp,
        mirror,
        mask,
        shift,
        ..Axis::default()
    }
}

#[test]
fn shifts_coordinates_right_or_left() {
    let mut right = axis(false, false, 0, 1);
    right.high = 0x100;
    let mut left = axis(false, false, 0, 11);
    left.high = 0x100;

    assert_eq!(axis(false, false, 0, 0).shift(0x1_2345), (0x2345, true));
    assert_eq!(right.shift(-0x40), (-0x20, false));
    assert_eq!(left.shift(0x123), (0x2460, true));
    assert_eq!(axis(false, false, 0, 15).shift(0x4000), (-0x8000, false));
}

#[test]
fn makes_coordinates_relative_to_the_tile_origin() {
    let axis = Axis {
        low: 4,
        ..Axis::default()
    };

    assert_eq!(axis.relative(100), 68);
}

#[test]
fn clamps_to_the_tile_bounds() {
    let mut clamped = axis(true, false, 0, 0);
    clamped.low = 4;
    clamped.high = 0x40;

    assert_eq!(axis(false, false, 3, 0).clamp(0x45, true), (2, 5));
    assert_eq!(clamped.clamp(0x45, true), (15, 0));
    assert_eq!(clamped.clamp(0x45, false), (2, 5));
    assert_eq!(clamped.clamp(0x1_0045, false), (0, 0));
}

#[test]
fn masks_and_mirrors_coordinates() {
    assert_eq!(axis(false, false, 0, 0).mask(0x123), 0x123);
    assert_eq!(axis(false, false, 3, 0).mask(0x0D), 5);
    assert_eq!(axis(false, true, 3, 0).mask(0x0D), 2);
    assert_eq!(axis(false, true, 3, 0).mask(0x05), 5);
    assert_eq!(axis(false, false, 12, 0).mask(0x1FFF), 0x3FF);
    assert_eq!(axis(false, true, 12, 0).mask(0x400), 0x3FF);
}

#[test]
fn finds_the_next_texel_after_masking() {
    let plain = axis(false, false, 2, 0);
    let mirrored = axis(false, true, 2, 0);

    assert_eq!(axis(false, false, 0, 0).coupled(7, 0x3FF), (7, 1));
    assert_eq!(plain.coupled(3, 0x3FF), (3, -3));
    assert_eq!(plain.coupled(3, 0xFF), (3, -3));
    assert_eq!(plain.coupled(1, 0x3FF), (1, 1));
    assert_eq!(mirrored.coupled(3, 0x3FF), (3, 0));
    assert_eq!(mirrored.coupled(5, 0x3FF), (2, -1));
    assert_eq!(mirrored.coupled(1, 0x3FF), (1, 1));
}

#[test]
fn sets_tile_attributes_and_keeps_its_size() {
    let mut tile = Tile::default();
    tile.resize((8 << 44) | (4 << 32) | (0x7C << 12) | 0x3C);
    let word = (2 << 53)
        | (1 << 51)
        | (4 << 41)
        | (0x100 << 32)
        | (7 << 24)
        | (5 << 20)
        | (1 << 19)
        | (4 << 14)
        | (1 << 10)
        | (1 << 8)
        | (3 << 4)
        | 15;

    tile.set(word);

    assert_eq!(
        tile,
        Tile {
            format: COLOR_INDEX,
            size: 1,
            line: 4,
            address: 0x100,
            palette: 5,
            s: Axis {
                clamp: false,
                mirror: true,
                mask: 3,
                shift: 15,
                low: 8,
                high: 0x7C,
            },
            t: Axis {
                clamp: true,
                mirror: false,
                mask: 4,
                shift: 1,
                low: 4,
                high: 0x3C,
            },
        }
    );
}

#[test]
fn decodes_the_texture_image() {
    let image = Image::decode((3 << 53) | (2 << 51) | (0x13F << 32) | 0xFF12_3456);

    assert_eq!(
        image,
        Image {
            format: INTENSITY_ALPHA,
            size: 2,
            width: 320,
            address: 0x12_3456,
        }
    );
    assert_eq!(image.bytes(3), 6);
    assert_eq!(Image { size: 0, ..image }.bytes(5), 2);
    assert_eq!(Image { size: 3, ..image }.bytes(5), 20);
    assert_eq!(RGBA + YUV, 1);
}
