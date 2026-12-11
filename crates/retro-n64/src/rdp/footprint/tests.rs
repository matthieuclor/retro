use super::*;
use crate::rdp::FILL;

const SCISSOR: u64 = (0x2D << 56) | (1280 << 12) | 960;
const COLOR_IMAGE: u64 = (0x3F << 56) | (2 << 51) | (319 << 32) | 0x1001;
const DEPTH_IMAGE: u64 = (0x3E << 56) | 0x40_0401;
const FILL_RECTANGLE: u64 = (0x36 << 56) | (8 << 44) | (8 << 32);

fn effects(words: &[u64]) -> Vec<Effects> {
    let mut footprint = Footprint::default();
    words
        .iter()
        .filter_map(|&word| footprint.push(word))
        .collect()
}

fn last(words: &[u64]) -> Effects {
    effects(words).pop().unwrap()
}

fn modes(cycle: u64, flags: u64) -> u64 {
    (0x2F << 56) | (cycle << 52) | flags
}

fn texture_image(size: u64, width: u64, address: u64) -> u64 {
    (0x3D << 56) | (size << 51) | ((width - 1) << 32) | address
}

fn load(command: u64, sl: u64, tl: u64, sh: u64, th: u64) -> u64 {
    (command << 56) | (sl << 44) | (tl << 32) | (sh << 12) | th
}

#[test]
fn completes_commands_on_their_last_word() {
    let mut footprint = Footprint::default();

    let pushed: Vec<_> = [0x0800_0000_0000_0000, 0, 0, 0, 0x2900_0000_0000_0000]
        .into_iter()
        .map(|word| footprint.push(word).is_some())
        .collect();

    assert_eq!(pushed, [false, false, false, true, true]);
    assert!(last(&[0x2900_0000_0000_0000]).sync);
    assert_eq!(last(&[0x2100_0000_0000_0000]), Effects::default());
}

#[test]
fn writes_the_scissored_color_image_when_filling() {
    let effects = last(&[
        SCISSOR,
        COLOR_IMAGE,
        DEPTH_IMAGE,
        modes(FILL, 1 << DEPTH_UPDATE),
        FILL_RECTANGLE,
    ]);

    assert_eq!(
        effects.writes,
        [Some(0x1000..0x1000 + (320 * 240 + 322) * 2 + SLACK), None]
    );
    assert_eq!(effects.reads, None);
}

#[test]
fn writes_the_depth_image_when_shading_with_depth() {
    for flag in [DEPTH_COMPARE, DEPTH_UPDATE] {
        for cycle in [ONE_CYCLE, TWO_CYCLE] {
            let effects = last(&[
                SCISSOR,
                COLOR_IMAGE,
                DEPTH_IMAGE,
                modes(cycle, 1 << flag),
                0x0800_0000_0000_0000,
                0,
                0,
                0,
            ]);

            assert_eq!(
                effects.writes[1],
                Some(0x40_0400..0x40_0400 + (320 * 240 + 322) * 2 + SLACK)
            );
        }
    }
    assert_eq!(last(&[modes(ONE_CYCLE, 0), FILL_RECTANGLE]).writes[1], None);
}

#[test]
fn starts_copies_early_and_aligns_wide_pixels() {
    let copy = last(&[
        SCISSOR,
        COLOR_IMAGE,
        modes(COPY, 0),
        0x2400_0000_0000_0000,
        0,
    ]);
    let wide = last(&[
        (0x2D << 56) | (4 << 32) | (4 << 12) | 8,
        (0x3F << 56) | (3 << 51) | (3 << 32) | 0x103,
        FILL_RECTANGLE,
    ]);
    let narrow = last(&[(0x3F << 56) | 0x103, FILL_RECTANGLE]);

    assert_eq!(
        copy.writes[0],
        Some(0x1000 - SLACK..0x1000 + (320 * 240 + 322) * 2 + SLACK)
    );
    assert_eq!(
        wide.writes[0],
        Some(0x100 + 16..0x100 + (8 + 3) * 4 + SLACK)
    );
    assert_eq!(narrow.writes[0], Some(0x103..0x103 + 2 + SLACK));
}

#[test]
fn reads_the_rows_a_tile_load_covers() {
    let tile = last(&[texture_image(2, 64, 0x2000), load(0x34, 8, 4, 36, 12)]);
    let tlut = last(&[texture_image(2, 64, 0x2000), load(0x30, 0, 0, 60, 0)]);
    let wide = last(&[texture_image(3, 16, 0x2000), load(0x34, 0, 0, 0, 0)]);

    assert_eq!(
        tile.reads,
        Some(0x2000 + (64 + 2) * 2..0x2000 + (64 * 3 + 2) * 2 + 2 * 8 + SLACK)
    );
    assert_eq!(tlut.reads, Some(0x2000..0x2000 + 16 * 2 + SLACK));
    assert_eq!(wide.reads, Some(0x2000..0x2000 + 8 + SLACK));
}

#[test]
fn reads_the_texels_a_block_load_covers() {
    let block = last(&[texture_image(1, 32, 0x3000), load(0x33, 4, 2, 19, 0)]);

    assert_eq!(
        block.reads,
        Some(0x3000 + 32 * 2 + 4..0x3000 + 32 * 2 + 4 + 2 * 8 + SLACK)
    );
}

#[test]
fn reads_nothing_for_empty_loads() {
    assert_eq!(
        last(&[texture_image(0, 64, 0x2000), load(0x34, 0, 0, 4, 4)]).reads,
        None
    );
    assert_eq!(
        last(&[texture_image(2, 64, 0x2000), load(0x34, 0, 8, 4, 4)]).reads,
        None
    );
}

#[test]
fn covers_everything_when_a_region_wraps() {
    let effects = last(&[texture_image(2, 1024, 0xFF_F000), load(0x34, 0, 0, 0, 16)]);

    assert_eq!(effects.reads, Some(0..SPACE));
}

fn triangle(top: u64, middle: u64, bottom: u64, low_x: i64, major_slope: i64) -> [u64; 4] {
    [
        (0x08 << 56) | (bottom << 32) | (middle << 16) | top,
        ((low_x << 16) as u64) << 32,
        (major_slope << 16) as u32 as u64,
        0,
    ]
}

#[test]
fn stalls_for_the_documented_sync_lengths() {
    assert_eq!(
        [0x26, 0x27, 0x28, 0x29].map(|command| last(&[command << 56]).clocks),
        [25, 50, 33, 0]
    );
}

#[test]
fn times_rectangles_by_cycle_type() {
    let time = |cycle: u64| last(&[SCISSOR, COLOR_IMAGE, modes(cycle, 0), FILL_RECTANGLE]).clocks;

    assert_eq!(time(FILL), 16 + 3 + 3);
    assert_eq!(time(ONE_CYCLE), 16 + 2 + 4);
    assert_eq!(time(TWO_CYCLE), 16 + 2 + 8);
}

#[test]
fn walks_the_rows_above_the_scissor_and_halves_interlaced_ones() {
    let lowered = (0x2D << 56) | (4 << 32) | (1280 << 12) | 960;
    let interlaced = SCISSOR | (1 << 25);
    let time =
        |scissor: u64| last(&[scissor, COLOR_IMAGE, modes(ONE_CYCLE, 0), FILL_RECTANGLE]).clocks;

    assert_eq!(time(lowered), 16 + 2 + 2);
    assert_eq!(time(interlaced), 16 + 1 + 2);
}

#[test]
fn times_triangles_by_their_area() {
    let mut flat = vec![SCISSOR, COLOR_IMAGE, modes(ONE_CYCLE, 0)];
    flat.extend(triangle(0, 20, 40, 100, 0));
    let mut slanted = vec![SCISSOR, COLOR_IMAGE, modes(ONE_CYCLE, 0)];
    slanted.extend(triangle(0, 20, 40, 100, 2));
    let mut clipped = vec![
        (0x2D << 56) | (40 << 12) | 960,
        COLOR_IMAGE,
        modes(ONE_CYCLE, 0),
    ];
    clipped.extend(triangle(0, 20, 40, 100, 0));

    assert_eq!(last(&flat).clocks, 16 + 10 + 500);
    assert_eq!(last(&slanted).clocks, 16 + 10 + 450);
    assert_eq!(last(&clipped).clocks, 16 + 10 + 50);
}

#[test]
fn times_texture_loads_by_their_texels() {
    let time = |size: u64, words: u64| last(&[texture_image(size, 64, 0x2000), words]).clocks;

    assert_eq!(time(2, load(0x34, 8, 4, 36, 12)), 16 + 3 + 6);
    assert_eq!(time(1, load(0x33, 4, 2, 19, 0)), 16 + 1 + 2);
    assert_eq!(time(2, load(0x30, 0, 0, 60, 0)), 16 + 1 + 16);
    assert_eq!(time(2, load(0x34, 8, 12, 4, 4)), 16);
}
