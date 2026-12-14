use super::*;
use crate::rdram::Cells;

fn tile(format: u32, size: u32, line: u32) -> Tile {
    Tile {
        format,
        size,
        line,
        ..Tile::default()
    }
}

fn tmem(words: &[(usize, u16)]) -> Tmem {
    let mut tmem = Tmem::default();
    for &(index, value) in words {
        tmem.words[index] = value;
    }
    tmem
}

fn image(size: u32, width: u32, address: u32) -> Image {
    Image {
        format: RGBA,
        size,
        width,
        address,
    }
}

fn load_word(sl: u64, tl: u64, sh: u64, th: u64) -> u64 {
    (sl << 44) | (tl << 32) | (sh << 12) | th
}

#[test]
fn expands_sixteen_bit_colors() {
    assert_eq!(rgba16(0xF801), [0xFF, 0, 0, 0xFF]);
    assert_eq!(rgba16(0x07C0), [0, 0xFF, 0, 0]);
    assert_eq!(rgba16(0x0042), [0, 0x08, 0x08, 0]);
}

#[test]
fn reads_small_rgba_and_color_index_texels() {
    let tmem = tmem(&[(0, 0x12AB), (3, 0x00CD)]);

    assert_eq!(tmem.texel(&tile(RGBA, 0, 1), 0, 0), [0x11; 4]);
    assert_eq!(tmem.texel(&tile(RGBA, 0, 1), 1, 0), [0x22; 4]);
    assert_eq!(tmem.texel(&tile(RGBA, 1, 1), 1, 0), [0xAB; 4]);
    assert_eq!(tmem.texel(&tile(COLOR_INDEX, 1, 1), 0, 0), [0x12; 4]);
    assert_eq!(tmem.texel(&tile(4, 1, 0), 3, 1), [0xCD; 4]);
    let palette = Tile {
        palette: 3,
        ..tile(COLOR_INDEX, 0, 1)
    };
    assert_eq!(tmem.texel(&palette, 3, 0), [0x3B; 4]);
}

#[test]
fn reads_wide_rgba_texels_with_odd_row_swaps() {
    let tmem = tmem(&[(1, 0xF801), (2, 0x1234), (2 | UPPER, 0x5678), (6, 0x07C1)]);

    assert_eq!(tmem.texel(&tile(RGBA, 2, 1), 1, 0), rgba16(0xF801));
    assert_eq!(tmem.texel(&tile(RGBA, 2, 1), 0, 1), rgba16(0x07C1));
    assert_eq!(
        tmem.texel(&tile(RGBA, 3, 1), 2, 0),
        [0x12, 0x34, 0x56, 0x78]
    );
}

#[test]
fn reads_intensity_texels() {
    let tmem = tmem(&[(0, 0xBAB0), (1, 0x80FF)]);

    assert_eq!(
        tmem.texel(&tile(INTENSITY_ALPHA, 0, 1), 0, 0),
        [0xB6, 0xB6, 0xB6, 0xFF]
    );
    assert_eq!(
        tmem.texel(&tile(INTENSITY_ALPHA, 0, 1), 1, 0),
        [0xB6, 0xB6, 0xB6, 0]
    );
    assert_eq!(
        tmem.texel(&tile(INTENSITY_ALPHA, 1, 1), 0, 0),
        [0xBB, 0xBB, 0xBB, 0xAA]
    );
    assert_eq!(
        tmem.texel(&tile(INTENSITY_ALPHA, 2, 1), 1, 0),
        [0x80, 0x80, 0x80, 0xFF]
    );
    assert_eq!(
        tmem.texel(&tile(COLOR_INDEX, 2, 1), 1, 0),
        [0x80, 0xFF, 0x80, 0xFF]
    );
}

#[test]
fn reads_quads_like_single_texels() {
    let mut tmem = Tmem::default();
    for (index, word) in tmem.words.iter_mut().enumerate() {
        *word = (index as u16).wrapping_mul(0x9E37) ^ 0x5A5A;
    }
    for format in [RGBA, COLOR_INDEX, INTENSITY_ALPHA, 4] {
        for size in 0..4 {
            let tile = tile(format, size, 2);
            let quad = tmem.quad(&tile, [3, 4], [1, 2]);
            let texels = [(3, 1), (4, 1), (3, 2), (4, 2)].map(|(s, t)| tmem.texel(&tile, s, t));

            assert_eq!(quad, texels, "format {format} size {size}");
        }
    }
}

#[test]
fn reads_yuv_texels() {
    let tmem = tmem(&[
        (0, 0x90A0),
        (1, 0x7060),
        (UPPER, 0x1020),
        (UPPER + 1, 0x3040),
    ]);
    let wide = tile(YUV, 2, 1);
    let full = tile(YUV, 3, 1);

    assert_eq!(tmem.texel(&tile(YUV, 1, 1), 1, 0), [0x20, 0x20, 0xA0, 0xA0]);
    assert_eq!(tmem.texel(&tile(YUV, 0, 1), 0, 0), [0x19, 0x19, 0x99, 0x99]);
    assert_eq!(tmem.texel(&wide, 0, 0), [0x10, 0x20, 0x10, 0x10]);
    assert_eq!(tmem.texel(&wide, 1, 0), [0x10, 0x20, 0x20, 0x20]);
    assert_eq!(tmem.texel(&wide, 2, 0), [-0x10, -0x20, 0x30, 0x30]);
    assert_eq!(
        tmem.texel_with_chroma(&wide, 0, 0, 2),
        [-0x10, -0x20, 0x10, 0x10]
    );
    assert_eq!(tmem.texel(&full, 0, 0), [0x10, 0x20, 0x10, 0x20]);
    assert_eq!(tmem.texel(&full, 1, 0), [0x10, 0x20, 0x20, 0x20]);
}

#[test]
fn finds_palette_indices() {
    let tmem = tmem(&[(0, 0x12AB), (1, 0x3456)]);
    let palette = Tile {
        palette: 5,
        ..tile(COLOR_INDEX, 0, 1)
    };

    assert_eq!(
        tmem.palette_indices(&tile(YUV, 0, 1), [1, 0], [0, 0])[0],
        0xA
    );
    assert_eq!(
        tmem.palette_indices(&tile(YUV, 2, 1), [1, 0], [0, 0])[0],
        0xAB
    );
    assert_eq!(
        tmem.palette_indices(&tile(COLOR_INDEX, 1, 1), [0, 0], [0, 0])[0],
        0x12
    );
    assert_eq!(tmem.palette_indices(&palette, [1, 0], [0, 0])[0], 0x52);
    assert_eq!(
        tmem.palette_indices(&tile(COLOR_INDEX, 2, 1), [1, 0], [0, 0])[0],
        0x34
    );
}

#[test]
fn looks_up_palette_entries_by_bank() {
    let tmem = tmem(&[
        (UPPER | (5 << 2) | 1, 0xF801),
        (UPPER | (5 << 2) | 2, 0x80FF),
    ]);

    assert_eq!(tmem.palette(5, 1, false), 0xF801);
    assert_eq!(tmem.palette(5, 1, true), 0x80FF);
    assert_eq!(tmem.lookup(5, 1, false, false), rgba16(0xF801));
    assert_eq!(tmem.lookup(5, 2, false, true), [0x80, 0x80, 0x80, 0xFF]);
}

#[test]
fn builds_color_indices_from_shorts() {
    let small = Tile {
        palette: 7,
        ..tile(COLOR_INDEX, 0, 1)
    };
    let large = tile(COLOR_INDEX, 1, 1);

    assert_eq!(color_index(&small, 0x1234, 0), 0x71);
    assert_eq!(color_index(&small, 0x1234, 3), 0x74);
    assert_eq!(color_index(&large, 0x1234, 0), 0x12);
    assert_eq!(color_index(&large, 0x1234, 2), 0x34);
}

#[test]
fn ignores_four_bit_texture_images() {
    let rdram = [0xFF; 16];
    let mut hidden = Vec::new();
    let rdram = Cells::from(&rdram[..]);
    let memory = Memory::new(&rdram, &mut hidden);
    let mut tmem = Tmem::default();

    tmem.load(
        &memory,
        &image(0, 4, 0),
        &tile(RGBA, 0, 1),
        Load::Tile,
        load_word(0, 0, 12, 4),
    );

    assert_eq!(tmem, Tmem::default());
}

#[test]
fn loads_tiles_row_by_row() {
    let rdram: Vec<u8> = (1..=8u16).flat_map(|short| short.to_be_bytes()).collect();
    let mut hidden = Vec::new();
    let rdram = Cells::from(&rdram[..]);
    let memory = Memory::new(&rdram, &mut hidden);
    let target = tile(RGBA, 2, 1);
    let mut tmem = Tmem::default();

    tmem.load(
        &memory,
        &image(2, 4, 0),
        &target,
        Load::Tile,
        load_word(0, 0, 12, 4),
    );

    for t in 0..2 {
        for s in 0..4 {
            let expected = (t * 4 + s + 1) as u32;
            assert_eq!(tmem.texel(&target, s, t), rgba16(expected));
        }
    }
}

#[test]
fn loads_blocks_with_the_line_delta() {
    let rdram: Vec<u8> = (0..16).collect();
    let mut hidden = Vec::new();
    let rdram = Cells::from(&rdram[..]);
    let memory = Memory::new(&rdram, &mut hidden);
    let mut tmem = Tmem::default();

    tmem.load(
        &memory,
        &image(1, 16, 0),
        &tile(RGBA, 1, 0),
        Load::Block,
        load_word(0, 0, 15, 0x800),
    );

    let target = tile(RGBA, 1, 1);
    for t in 0..2 {
        for s in 0..8 {
            assert_eq!(tmem.texel(&target, s, t), [t * 8 + s; 4]);
        }
    }
}

#[test]
fn loads_palettes_four_times() {
    let rdram = [0xF8, 0x01, 0x07, 0xC1, 0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC];
    let mut hidden = Vec::new();
    let rdram = Cells::from(&rdram[..]);
    let memory = Memory::new(&rdram, &mut hidden);
    let target = Tile {
        address: 0x100,
        ..Tile::default()
    };
    let mut aligned = Tmem::default();
    let mut unaligned = Tmem::default();

    aligned.load(
        &memory,
        &image(2, 2, 0),
        &target,
        Load::Tlut,
        load_word(0, 0, 4, 0),
    );
    unaligned.load(
        &memory,
        &image(2, 2, 1),
        &target,
        Load::Tlut,
        load_word(0, 0, 0, 0),
    );

    for bank in 0..4 {
        assert_eq!(aligned.palette(0, bank, false), 0xF801);
        assert_eq!(aligned.palette(1, bank, false), 0x07C1);
    }
    assert_eq!(unaligned.palette(0, 0, false), 0x0107);
    assert_eq!(unaligned.palette(0, 1, false), 0xC112);
}

#[test]
fn splits_thirty_two_bit_texels_across_halves() {
    let rdram: Vec<u8> = (0x10..0x20).collect();
    let mut hidden = Vec::new();
    let rdram = Cells::from(&rdram[..]);
    let memory = Memory::new(&rdram, &mut hidden);
    let target = tile(RGBA, 3, 1);
    let mut tmem = Tmem::default();

    tmem.load(
        &memory,
        &image(3, 2, 0),
        &target,
        Load::Tile,
        load_word(0, 0, 4, 4),
    );

    assert_eq!(tmem.texel(&target, 0, 0), [0x10, 0x11, 0x12, 0x13]);
    assert_eq!(tmem.texel(&target, 1, 0), [0x14, 0x15, 0x16, 0x17]);
    assert_eq!(tmem.texel(&target, 0, 1), [0x18, 0x19, 0x1A, 0x1B]);
    assert_eq!(tmem.texel(&target, 1, 1), [0x1C, 0x1D, 0x1E, 0x1F]);
}

#[test]
fn splits_yuv_texels_into_chroma_and_luma() {
    let rdram = [0x90, 0x10, 0xA0, 0x20, 0x70, 0x30, 0x60, 0x40];
    let mut hidden = Vec::new();
    let rdram = Cells::from(&rdram[..]);
    let memory = Memory::new(&rdram, &mut hidden);
    let target = tile(YUV, 2, 1);
    let mut tmem = Tmem::default();

    tmem.load(
        &memory,
        &image(2, 4, 0),
        &target,
        Load::Tile,
        load_word(0, 0, 12, 0),
    );

    assert_eq!(tmem.texel(&target, 0, 0), [0x10, 0x20, 0x10, 0x10]);
    assert_eq!(tmem.texel(&target, 1, 0), [0x10, 0x20, 0x20, 0x20]);
    assert_eq!(tmem.texel(&target, 2, 0), [-0x10, -0x20, 0x30, 0x30]);
    assert_eq!(tmem.texel(&target, 3, 0), [-0x10, -0x20, 0x40, 0x40]);
}

#[test]
fn copies_four_texels_per_row() {
    let tmem = tmem(&[
        (0, 0x1111),
        (1, 0x2222),
        (2, 0x3333),
        (3, 0x4444),
        (4, 0x5555),
        (5, 0x6666),
        (6, 0x7777),
        (7, 0x8888),
        (UPPER, 0xA),
        (UPPER + 1, 0xB),
        (UPPER + 2, 0xC),
        (UPPER + 3, 0xD),
    ]);
    let target = tile(RGBA, 2, 1);

    assert_eq!(
        tmem.copy(&target, [0, 1, 2, 3], 0, false),
        Copied {
            shorts: [0x1111, 0x2222, 0x3333, 0x4444, 0xA, 0xB, 0xC, 0xD],
            upper: [false; 6],
            nibbles: [0, 4, 4, 8, 12, 12],
        }
    );
    assert_eq!(
        tmem.copy(&target, [0, 1, 2, 3], 1, false).shorts[..4],
        [0x7777, 0x8888, 0x5555, 0x6666]
    );
    let high = Tile {
        address: 0x100,
        ..target
    };
    assert_eq!(tmem.copy(&high, [0, 1, 2, 3], 0, false).upper, [true; 6]);
}

#[test]
fn copies_palette_entries_for_color_indices() {
    let tmem = tmem(&[
        (0, 0x0102),
        (1, 0x0304),
        (UPPER | (1 << 2), 0xAAAA),
        (UPPER | (2 << 2) | 1, 0xBBBB),
        (UPPER | (3 << 2) | 2, 0xCCCC),
        (UPPER | (4 << 2) | 3, 0xDDDD),
    ]);

    let copied = tmem.copy(&tile(COLOR_INDEX, 1, 1), [0, 1, 2, 3], 0, true);

    assert_eq!(
        copied.shorts,
        [
            0x0102, 0x0102, 0x0304, 0x0304, 0xAAAA, 0xBBBB, 0xCCCC, 0xDDDD
        ]
    );
}

#[test]
fn copies_yuv_chroma_at_doubled_offsets() {
    let copied = Tmem::default().copy(&tile(YUV, 2, 1), [0, 1, 2, 3], 0, false);

    assert_eq!(copied.nibbles, [0, 4, 2, 4, 10, 6]);
}
