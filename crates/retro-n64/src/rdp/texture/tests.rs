use super::super::{
    Modes,
    framebuffer::Memory,
    tile::{Axis, COLOR_INDEX, INTENSITY_ALPHA, Image},
    tmem::{Load, Tmem, rgba16},
};
use super::*;
use crate::rdram::Cells;

const MID: u64 = 1 << MID_TEXEL;
const BILERP0: u64 = 1 << 43;
const BILERP1: u64 = 1 << 42;
const CONVERTED: u64 = 1 << CONVERT;
const FILTER: u64 = 1 << FILTERED;
const PALETTE: u64 = 1 << TLUT;

fn open() -> Axis {
    Axis {
        high: 0xFFF,
        ..Axis::default()
    }
}

fn tile(format: u32, size: u32) -> Tile {
    Tile {
        format,
        size,
        line: 1,
        s: open(),
        t: open(),
        ..Tile::default()
    }
}

fn load(tmem: &mut Tmem, rdram: &[u8], image: Image, tile: &Tile, kind: Load, word: u64) {
    let mut hidden = Vec::new();
    let rdram = Cells::from(rdram);
    let memory = Memory::new(&rdram, &mut hidden);
    tmem.load(&memory, &image, tile, kind, word);
}

fn image(size: u32, width: u32, address: u32) -> Image {
    Image {
        format: 0,
        size,
        width,
        address,
    }
}

fn intensity(modes: u64) -> Rdp {
    let mut rdp = Rdp {
        modes: Modes(modes),
        ..Rdp::default()
    };
    rdp.tiles[0] = tile(INTENSITY_ALPHA, 2);
    let bytes = [0x00, 0xFF, 0x40, 0xFF, 0x80, 0xFF, 0xC0, 0xFF, 0, 0, 0, 0];
    let word = (1 << 14) | (1 << 2);
    load(
        &mut rdp.tmem,
        &bytes,
        image(2, 2, 0),
        &rdp.tiles[0],
        Load::Tile,
        word,
    );
    rdp
}

fn gray(value: i32) -> Rgba {
    [value, value, value, 0xFF]
}

#[test]
fn approximates_the_reciprocal_of_w() {
    assert_eq!(reciprocal(0x4000), (0, 0x4000));
    assert_eq!(reciprocal(1), (14, 0x4000));
    assert_eq!(reciprocal(0x6000), (0, 0x2AAB));
    assert_eq!(reciprocal(0x4080), (0, 0x3F82));
}

#[test]
fn divides_coordinates_by_w() {
    assert_eq!(divide(0x1_8000, 0x10, 0, false), (0x1_8000, 0x10));
    assert_eq!(divide(0x100, -0x100, 0x4000, true), (0x200, 0x1_FE00));
    assert_eq!(divide(0x7FFF, -0x7FFF, 1, true), (0x5_8000, 0x2_8000));
    assert_eq!(divide(0, 0, 0, true), (0x4_0000, 0x4_0000));
}

#[test]
fn saturates_out_of_range_coordinates() {
    assert_eq!(saturate(0x4_0000), 0x7FFF);
    assert_eq!(saturate(0x2_0000), 0x8000);
    assert_eq!(saturate(0x8000), 0x7FFF);
    assert_eq!(saturate(0x1_0000), 0x8000);
    assert_eq!(saturate(0x1_8000), 0x8000);
    assert_eq!(saturated((0x1234, 0x4_0000)), (0x1234, 0x7FFF));
}

#[test]
fn interpolates_three_texels() {
    let texels = [0, 0x20, 0x40, 0x60];
    let factors = Some([0x10, 0x20, 5]);

    assert_eq!(interpolate(texels, (0x10, 0x08), false, false, None), 0x20);
    assert_eq!(interpolate(texels, (0x18, 0x10), true, false, None), 0x38);
    assert_eq!(interpolate(texels, (0x10, 0x10), true, true, None), 0x30);
    assert_eq!(interpolate(texels, (0, 0), false, false, factors), 0xF);
    assert_eq!(interpolate(texels, (0, 0), true, false, factors), -5);
    assert_eq!(interpolate(texels, (0, 0), true, true, factors), -29);
}

#[test]
fn converts_yuv_with_the_coefficients() {
    let rdp = Rdp {
        convert: [0x100, -0x80, -0x100, 0x200],
        ..Rdp::default()
    };

    assert_eq!(
        rdp.convert_color([0x10, 0x20, 0, 0], 0x40),
        [0x60, 0x18, 0x60, 0x40]
    );
}

#[test]
fn fetches_four_neighbouring_texels() {
    let filtered = intensity(FILTER);
    let point = intensity(0);
    let tile = filtered.tiles[0];

    assert_eq!(
        filtered.quad(&tile, (0, 1), (0, 1), (false, false)),
        [gray(0), gray(0x40), gray(0x80), gray(0xC0)]
    );
    assert_eq!(
        point.quad(&tile, (0, 1), (0, 1), (false, false)),
        [gray(0); 4]
    );
}

#[test]
fn fetches_packed_yuv_texels_and_swaps_luma() {
    let mut rdp = Rdp {
        modes: Modes(FILTER),
        ..Rdp::default()
    };
    let packed = tile(YUV, 1);
    let bytes = [0x10, 0, 0x20, 0, 0x30, 0, 0x40, 0];
    load(
        &mut rdp.tmem,
        &bytes,
        image(1, 8, 0),
        &packed,
        Load::Tile,
        7 << 14,
    );

    assert_eq!(
        rdp.quad(&packed, (0, 1), (0, 1), (true, false)),
        [
            [-0x70, -0x70, 0, 0],
            [-0x50, -0x50, 0, 0],
            [-0x80, -0x80, 0x30, 0x30],
            [-0x80, -0x80, 0x10, 0x10],
        ]
    );
}

#[test]
fn fetches_palette_colors_per_bank() {
    let mut rdp = Rdp {
        modes: Modes(FILTER | PALETTE),
        ..Rdp::default()
    };
    let indexed = tile(COLOR_INDEX, 1);
    let palette = Tile {
        address: 0x100,
        ..Tile::default()
    };
    let colors = [0x00, 0x00, 0xF8, 0x01, 0x07, 0xC1, 0x00, 0x3F];
    load(
        &mut rdp.tmem,
        &[1, 2, 3, 4, 0, 0, 0, 0],
        image(1, 8, 0),
        &indexed,
        Load::Tile,
        7 << 14,
    );
    load(
        &mut rdp.tmem,
        &colors,
        image(2, 4, 0),
        &palette,
        Load::Tlut,
        3 << 14,
    );

    assert_eq!(
        rdp.quad(&indexed, (0, 1), (0, 1), (false, false)),
        [rgba16(0xF801), rgba16(0x07C1), [0; 4], [0; 4]]
    );
    rdp.modes = Modes(FILTER | PALETTE | (1 << TLUT_INTENSITY));
    assert_eq!(
        rdp.quad(&indexed, (0, 1), (0, 1), (false, false))[0],
        [0xF8, 0xF8, 0xF8, 0x01]
    );
    rdp.modes = Modes(FILTER | PALETTE);
    assert_eq!(
        rdp.quad(&tile(YUV, 1), (0, 1), (0, 1), (true, false)),
        [[0xFF, 0, 0, 0], [0; 4], [0, 0, 0xFF, 0xFF], [0, 0, 0, 0xFF]]
    );
}

#[test]
fn samples_single_texels() {
    let previous = [0x1F0, 2, 0x30, 4];

    assert_eq!(
        intensity(BILERP0).sample((0x20, 0x20), 0, 0, previous),
        gray(0xC0)
    );
    assert_eq!(
        intensity(BILERP1 | CONVERTED).sample((0x20, 0x20), 0, 1, previous),
        [0x30; 4]
    );
    assert_eq!(intensity(0).sample((0x20, 0x20), 0, 0, previous), [0xC0; 4]);
    assert_eq!(
        intensity(CONVERTED).sample((0x20, 0x20), 0, 1, previous),
        [0x30; 4]
    );
}

#[test]
fn filters_between_texels() {
    let filtered = intensity(FILTER | BILERP0);

    assert_eq!(filtered.sample((0x10, 0), 0, 0, [0; 4]), gray(0x20));
    assert_eq!(filtered.sample((0x10, 0x10), 0, 0, [0; 4]), gray(0x60));
    assert_eq!(
        intensity(FILTER | BILERP0 | MID).sample((0x10, 0x10), 0, 0, [0; 4]),
        gray(0x60)
    );
    assert_eq!(
        intensity(FILTER | BILERP1 | CONVERTED).sample((0, 0), 0, 1, [0x80, 0, 0x10, 0]),
        [0x30, 0x30, 0x30, 0x10]
    );
}

#[test]
fn converts_filtered_texels_without_interpolation() {
    assert_eq!(
        intensity(FILTER | CONVERTED).sample((0, 0), 0, 1, [1, 2, 0x1F0, 4]),
        [0x1F0; 4]
    );
    assert_eq!(
        intensity(FILTER).sample((0x10, 0x10), 0, 0, [0; 4]),
        [0xC0; 4]
    );
}

#[test]
fn samples_yuv_and_palette_tiles() {
    let mut rdp = intensity(FILTER | BILERP0);
    rdp.tiles[1] = tile(YUV, 2);
    rdp.tiles[2] = tile(COLOR_INDEX, 1);

    assert_eq!(rdp.sample((0x10, 0), 1, 0, [0; 4]), [0x190, 0x7F, 0, 0]);
    rdp.modes = Modes(PALETTE | BILERP0);
    assert_eq!(rdp.sample((0, 0), 2, 0, [0; 4]), [0; 4]);
}

#[test]
fn divides_and_samples_attribute_positions() {
    let rdp = intensity(BILERP0);

    assert_eq!(rdp.divided([0x10_0000, -0x10_0000, 0]), (0x10, 0x1_FFF0));
    assert_eq!(
        rdp.texel_at((0x20, 0x4_0000), 0, 0, [0; 4]),
        rdp.sample((0x20, 0x7FFF), 0, 0, [0; 4])
    );
}
