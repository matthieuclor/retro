use super::super::{COPY, Modes};
use super::*;
use crate::rdram::Cells;

const COPY_MODE: u64 = COPY << 52;

fn modes(bits: u64) -> u64 {
    (0x2F << 56) | bits
}

fn color_image(size: u64, width: u64) -> u64 {
    (0x3F << 56) | (size << 51) | ((width - 1) << 32)
}

fn scissor() -> u64 {
    (0x2D << 56) | (32 << 12) | 32
}

fn texture_image(size: u64, width: u64, address: u64) -> u64 {
    (0x3D << 56) | (size << 51) | ((width - 1) << 32) | address
}

fn set_tile(format: u64, size: u64, address: u64, tile: u64) -> u64 {
    (0x35 << 56) | (format << 53) | (size << 51) | (1 << 41) | (address << 32) | (tile << 24)
}

fn load(command: u64, tile: u64, sh: u64, th: u64) -> u64 {
    (command << 56) | (tile << 24) | (sh << 12) | th
}

fn rectangle(right: u64) -> [u64; 2] {
    [(0x24 << 56) | ((right * 4) << 44), (0x1000 << 16) | 0x400]
}

fn run(rdram: &mut [u8], commands: &[u64]) -> Rdp {
    let cells = Cells::from(&*rdram);
    let mut rdp = Rdp::default();
    for &word in commands {
        rdp.push(word, &cells);
    }
    rdram.copy_from_slice(&cells.to_vec());
    rdp
}

fn sixteen_bit_texture(rdram: &mut [u8]) -> Vec<u64> {
    rdram[0x100..0x108].copy_from_slice(&[0x11, 0x11, 0x22, 0x22, 0x33, 0x33, 0x44, 0x44]);
    vec![
        scissor(),
        texture_image(2, 4, 0x100),
        set_tile(RGBA as u64, 2, 0, 0),
        load(0x34, 0, 3 << 2, 0),
    ]
}

fn eight_bit_texture(rdram: &mut [u8]) -> Vec<u64> {
    rdram[0x100..0x108].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    vec![
        scissor(),
        texture_image(1, 8, 0x100),
        set_tile(COLOR_INDEX as u64, 1, 0, 0),
        load(0x34, 0, 7 << 2, 0),
    ]
}

#[test]
fn replicates_small_texels_into_bytes() {
    let tile = Tile {
        palette: 5,
        ..Tile::default()
    };

    assert_eq!(replicate(&tile, COLOR_INDEX, 0, 0x1234, 0), 0x51);
    assert_eq!(replicate(&tile, INTENSITY_ALPHA, 0, 0x1234, 1), 0x24);
    assert_eq!(replicate(&tile, RGBA, 0, 0x1234, 2), 0x33);
    assert_eq!(replicate(&tile, INTENSITY_ALPHA, 1, 0x1234, 0), 0x11);
    assert_eq!(replicate(&tile, RGBA, 1, 0x1234, 0), 0x12);
    assert_eq!(replicate(&tile, RGBA, 1, 0x1234, 2), 0x34);
    assert_eq!(replicate(&tile, RGBA, 3, 0x1234, 0), 0x12);
}

#[test]
fn masks_copied_bytes_by_alpha() {
    let plain = Rdp::default();
    let mut compare = Rdp {
        modes: Modes(1 << ALPHA_COMPARE),
        ..Rdp::default()
    };
    compare.blend_color[3] = 0x80;
    let dithered = Rdp {
        modes: Modes((1 << ALPHA_COMPARE) | (1 << RANDOM_ALPHA)),
        ..Rdp::default()
    };

    let threshold = noise(3, 5, 0, 3) & 0xFF;

    assert_eq!(plain.copy_mask(0, 2, 0, 0), 0xFF);
    assert_eq!(compare.copy_mask(0x0001_0000_0001_0000, 2, 0, 0), 0xCC);
    assert_eq!(compare.copy_mask(0x807F_FF00, 1, 0, 0), 0xCC);
    assert_ne!(threshold, 0);
    assert_eq!(dithered.copy_mask(0xFFFF_FFFF, 1, 3, 5), 0xFF);
    assert_eq!(dithered.copy_mask(0, 1, 3, 5), 0);
    assert_eq!(compare.copy_mask(u64::MAX, 0, 0, 0), 0);
}

#[test]
fn copies_sixteen_bit_texels_to_the_color_image() {
    let mut rdram = vec![0; 0x200];
    let mut commands = sixteen_bit_texture(&mut rdram);
    commands.extend([modes(COPY_MODE), color_image(2, 8)]);
    commands.extend(rectangle(3));

    run(&mut rdram, &commands);

    assert_eq!(
        rdram[..10],
        [0x11, 0x11, 0x22, 0x22, 0x33, 0x33, 0x44, 0x44, 0, 0]
    );
}

#[test]
fn skips_texels_failing_the_alpha_compare() {
    let mut rdram = vec![0; 0x200];
    let mut commands = sixteen_bit_texture(&mut rdram);
    commands.extend([modes(COPY_MODE | (1 << ALPHA_COMPARE)), color_image(2, 8)]);
    commands.extend(rectangle(3));

    run(&mut rdram, &commands);

    assert_eq!(rdram[..8], [0x11, 0x11, 0, 0, 0x33, 0x33, 0, 0]);
}

#[test]
fn copies_eight_bit_and_clears_four_bit_images() {
    let mut eight = vec![0; 0x200];
    let mut commands = eight_bit_texture(&mut eight);
    commands.extend([modes(COPY_MODE), color_image(1, 8)]);
    commands.extend(rectangle(3));
    run(&mut eight, &commands);

    let mut four = vec![0xFF; 0x200];
    let mut commands = eight_bit_texture(&mut four);
    commands.extend([modes(COPY_MODE), color_image(0, 8)]);
    commands.extend(rectangle(3));
    run(&mut four, &commands);

    let mut wide = vec![0xFF; 0x200];
    let mut commands = eight_bit_texture(&mut wide);
    commands.extend([modes(COPY_MODE), color_image(3, 8)]);
    commands.extend(rectangle(3));
    run(&mut wide, &commands);

    assert_eq!(eight[..5], [1, 2, 3, 4, 0]);
    assert_eq!(four[..5], [0, 0, 0, 0, 0xFF]);
    assert_eq!(wide[..8], [0xFF; 8]);
}

#[test]
fn copies_palette_colors() {
    let mut rdram = vec![0; 0x300];
    rdram[0x200..0x20A].copy_from_slice(&[0, 0, 0xAA, 0xAB, 0xBB, 0xBB, 0xCC, 0xCD, 0xDD, 0xDD]);
    let mut commands = eight_bit_texture(&mut rdram);
    commands.extend([
        texture_image(2, 5, 0x200),
        set_tile(0, 0, 0x100, 7),
        load(0x30, 7, 4 << 2, 0),
        modes(COPY_MODE | (1 << TLUT)),
        color_image(2, 8),
    ]);
    commands.extend(rectangle(3));

    run(&mut rdram, &commands);

    assert_eq!(rdram[..8], [0xAA, 0xAB, 0xBB, 0xBB, 0xCC, 0xCD, 0xDD, 0xDD]);
}

#[test]
fn packs_texels_of_every_layout() {
    let mut rdram = vec![0; 0x200];
    for (index, byte) in rdram[0x100..0x110].iter_mut().enumerate() {
        *byte = 0x10 + index as u8;
    }
    let mut rdp = run(
        &mut rdram,
        &[
            texture_image(3, 4, 0x100),
            set_tile(RGBA as u64, 3, 0, 0),
            load(0x34, 0, 3 << 2, 0),
            (0x32 << 56) | (3 << 12),
        ],
    );

    assert_eq!(rdp.tiles[0].s.high, 3);
    assert_eq!(rdp.copy_texels((0, 0), 0), 0x1014_181C_1819_1C1D);
    rdp.modes = Modes((1 << TLUT) | (1 << TLUT_INTENSITY));
    assert_eq!(rdp.copy_texels((0, 0), 0), 0);
}
