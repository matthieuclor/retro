use super::*;
use crate::rdram::Cells;

fn color_image(size: u64, width: u64, address: u64) -> u64 {
    (0x3F << 56) | (size << 51) | ((width - 1) << 32) | address
}

fn scissor(left: u64, top: u64, right: u64, bottom: u64) -> u64 {
    (0x2D << 56) | (left * 4) << 44 | (top * 4) << 32 | (right * 4) << 12 | (bottom * 4)
}

fn cycle(kind: u64) -> u64 {
    (0x2F << 56) | (kind << 52)
}

fn fill_rectangle(right: u64, bottom: u64, left: u64, top: u64) -> u64 {
    (0x36 << 56) | (right * 4) << 44 | (bottom * 4) << 32 | (left * 4) << 12 | (top * 4)
}

fn fill_color(color: u64) -> u64 {
    (0x37 << 56) | color
}

fn draw(commands: &[u64], rdram: &mut [u8]) -> Vec<bool> {
    let cells = Cells::from(&*rdram);
    let mut rdp = Rdp::default();
    let done = commands
        .iter()
        .map(|word| rdp.push(*word, &cells))
        .collect();
    rdram.copy_from_slice(&cells.to_vec());
    done
}

#[test]
fn fills_16_bit_pixels_up_to_the_scissor_edge() {
    let mut rdram = vec![0; 32];

    draw(
        &[
            scissor(0, 0, 4, 3),
            cycle(FILL),
            color_image(2, 4, 0),
            fill_color(0x1111_2222),
            fill_rectangle(5, 1, 1, 0),
        ],
        &mut rdram,
    );

    assert_eq!(rdram[..8], [0, 0, 0x22, 0x22, 0x11, 0x11, 0x22, 0x22]);
    assert_eq!(
        rdram[8..16],
        [0x11, 0x11, 0x22, 0x22, 0x11, 0x11, 0x22, 0x22]
    );
    assert_eq!(rdram[16..18], [0x11, 0x11]);
    assert_eq!(rdram[18..], [0; 14]);
}

#[test]
fn fills_8_and_32_bit_pixels() {
    let mut rdram = vec![0; 16];
    let setup = [scissor(0, 0, 8, 8), cycle(FILL), fill_color(0x1122_3344)];

    draw(
        &[
            &setup[..],
            &[color_image(1, 4, 0), fill_rectangle(3, 0, 0, 0)],
        ]
        .concat(),
        &mut rdram,
    );
    draw(
        &[
            &setup[..],
            &[color_image(3, 2, 8), fill_rectangle(1, 0, 0, 0)],
        ]
        .concat(),
        &mut rdram,
    );

    assert_eq!(rdram[..4], [0x11, 0x22, 0x33, 0x44]);
    assert_eq!(rdram[8..], [0x11, 0x22, 0x33, 0x44, 0x11, 0x22, 0x33, 0x44]);
}

#[test]
fn skips_4_bit_images_other_cycle_types_and_memory_outside_rdram() {
    let mut rdram = vec![0; 16];

    for commands in [
        [cycle(FILL), color_image(0, 4, 0)],
        [cycle(2), color_image(2, 4, 0)],
        [cycle(FILL), color_image(2, 4, 12)],
    ] {
        draw(
            &[
                scissor(0, 0, 8, 8),
                commands[0],
                commands[1],
                fill_color(u64::from(u32::MAX)),
                fill_rectangle(3, 0, 0, 0),
            ],
            &mut rdram,
        );
    }

    assert_eq!(rdram[..12], [0; 12]);
    assert_eq!(rdram[12..], [0xFF; 4]);
}

#[test]
fn reports_full_syncs() {
    assert_eq!(
        draw(&[0x2700_0000_0000_0000, 0x2900_0000_0000_0000], &mut []),
        [true, true]
    );
}

#[test]
fn consumes_every_word_of_long_commands() {
    let mut rdram = vec![0; 8];
    let sync = 0x2900_0000_0000_0000;
    let mut commands = vec![scissor(0, 0, 8, 8), cycle(FILL), color_image(2, 4, 0)];
    for (command, length) in [
        (0x08, 4),
        (0x0F, 22),
        (0x0C, 12),
        (0x0A, 12),
        (0x09, 6),
        (0x24, 2),
    ] {
        commands.push(command << 56);
        commands.extend(std::iter::repeat_n(sync, length - 1));
    }

    let completed = draw(&commands, &mut rdram);

    assert_eq!(completed.iter().filter(|&&done| done).count(), 9);
}

fn triangle(left_major: bool, lines: [u64; 3], edges: [(f64, f64); 3]) -> Vec<u64> {
    let [low, middle, high] = lines;
    let fixed = |value: f64| (value * 65536.0) as i32 as u32 as u64;
    let mut words =
        vec![(0x08 << 56) | u64::from(left_major) << 55 | low << 32 | middle << 16 | high];
    words.extend(edges.map(|(x, slope)| fixed(x) << 32 | fixed(slope)));
    words
}

fn render(commands: &[u64]) -> Vec<String> {
    let mut rdram = vec![0; 64];
    let setup = [cycle(FILL), color_image(1, 8, 0), fill_color(0xFFFF_FFFF)];
    draw(&[&setup, commands].concat(), &mut rdram);
    rdram
        .chunks(8)
        .map(|row| {
            row.iter()
                .map(|byte| if *byte == 0 { '.' } else { '#' })
                .collect()
        })
        .collect()
}

#[test]
fn walks_a_left_major_triangle_down_to_its_tip() {
    let commands = [
        &[scissor(0, 0, 8, 8)][..],
        &triangle(true, [20, 0, 1], [(5.0, -1.0), (1.0, 0.0), (0.0, 0.0)]),
    ]
    .concat();

    assert_eq!(
        render(&commands),
        [
            ".####...", ".####...", ".###....", ".##.....", ".#......", "........", "........",
            "........"
        ]
    );
}

#[test]
fn switches_to_the_low_edge_at_the_middle_line_and_clips() {
    let commands = [
        &[scissor(0, 1, 5, 8)][..],
        &triangle(false, [16, 8, 0], [(4.0, 0.0), (6.0, 0.0), (2.0, 0.0)]),
    ]
    .concat();

    assert_eq!(
        render(&commands),
        [
            "........", "..####..", "....##..", "....##..", "........", "........", "........",
            "........"
        ]
    );
}

#[test]
fn latches_the_state_commands() {
    let mut rdp = Rdp::default();
    for word in [
        0x2A12_3456_0456_7890,
        0x2B00_0000_0ABC_DEF0,
        0x2C00_0000_0002_0003,
        0x2E00_0000_1234_5678,
        0x3800_0000_0102_0304,
        0x3900_0000_0506_0708,
        0x3A00_0042_090A_0B0C,
        0x3B00_0000_0D0E_0F10,
        0x3E00_0000_0100_0040,
    ] {
        rdp.push(word, &Cells::new(0));
    }

    assert_eq!(rdp.key_width, [0xABC, 0x123, 0x456]);
    assert_eq!(rdp.inputs.key_center, [0xDE, 0x04, 0x78, 0]);
    assert_eq!(rdp.inputs.key_scale, [0xF0, 0x56, 0x90, 0]);
    assert_eq!((rdp.inputs.k4, rdp.inputs.k5), (0x100, 3));
    assert_eq!(
        (rdp.primitive_depth, rdp.primitive_slope),
        (0x1234_0000, 0x5678)
    );
    assert_eq!(rdp.fog_color, [1, 2, 3, 4]);
    assert_eq!(rdp.blend_color, [5, 6, 7, 8]);
    assert_eq!(rdp.inputs.primitive, [9, 10, 11, 12]);
    assert_eq!(rdp.inputs.primitive_lod_fraction, 0x42);
    assert_eq!(rdp.inputs.environment, [13, 14, 15, 16]);
    assert_eq!(rdp.depth_image, 0x40);
}

const PRIMITIVE_COMBINE: u64 = (0x3C << 56)
    | (8 << 52)
    | (31 << 47)
    | (7 << 44)
    | (7 << 41)
    | (8 << 37)
    | (31 << 32)
    | (8 << 28)
    | (8 << 24)
    | (7 << 21)
    | (7 << 18)
    | (3 << 15)
    | (7 << 12)
    | (3 << 9)
    | (3 << 6)
    | (7 << 3)
    | 3;
const NO_DITHERING: u64 = 0xF << 36;
const RED: u64 = (0x3A << 56) | 0xF800_08FF;

fn shade(modes: u64, commands: &[u64]) -> Vec<u16> {
    let mut rdram = vec![0; 64];
    let setup = [
        scissor(0, 0, 4, 4),
        (0x2F << 56) | modes | NO_DITHERING,
        color_image(2, 4, 0),
        (0x3E << 56) | 32,
        PRIMITIVE_COMBINE,
        RED,
    ];
    draw(&[&setup, commands].concat(), &mut rdram);
    rdram[..32]
        .chunks(2)
        .map(|pixel| u16::from_be_bytes([pixel[0], pixel[1]]))
        .collect()
}

const RECTANGLE: [u16; 16] = [
    0, 0xF803, 0xF803, 0, 0, 0xF803, 0xF803, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

#[test]
fn draws_primitive_colored_rectangles_in_one_cycle_mode() {
    assert_eq!(shade(0, &[fill_rectangle(3, 2, 1, 0)]), RECTANGLE);
}

#[test]
fn draws_primitive_colored_rectangles_in_two_cycle_mode() {
    let modes = (TWO_CYCLE << 52) | (1 << ANTIALIAS);

    assert_eq!(shade(modes, &[fill_rectangle(3, 2, 1, 0)]), RECTANGLE);
    assert_eq!(
        shade(TWO_CYCLE << 52, &[fill_rectangle(3, 2, 1, 0)]),
        RECTANGLE
    );
}

#[test]
fn draws_clipped_right_major_triangles_at_a_constant_depth() {
    let modes = (1 << PRIMITIVE_DEPTH) | (1 << DEPTH_UPDATE) | (1 << ANTIALIAS);
    let commands = [
        &[0x2E00_0000_0100_0000][..],
        &triangle(false, [16, 8, 0], [(4.0, 0.0), (6.0, 0.0), (2.0, 0.0)]),
    ]
    .concat();

    let pixels = shade(modes, &commands);

    assert_eq!(pixels[..4], [0, 0, 0xF803, 0xF803]);
    assert_eq!(pixels[4..8], [0, 0, 0xF803, 0xF803]);
}

fn combine(first: [u64; 8], second: [u64; 8]) -> u64 {
    let [a0, b0, c0, d0, alpha_a0, alpha_b0, alpha_c0, alpha_d0] = first;
    let [a1, b1, c1, d1, alpha_a1, alpha_b1, alpha_c1, alpha_d1] = second;
    (0x3C << 56)
        | (a0 << 52)
        | (c0 << 47)
        | (alpha_a0 << 44)
        | (alpha_c0 << 41)
        | (a1 << 37)
        | (c1 << 32)
        | (b0 << 28)
        | (b1 << 24)
        | (alpha_a1 << 21)
        | (alpha_c1 << 18)
        | (d0 << 15)
        | (alpha_b0 << 12)
        | (alpha_d0 << 9)
        | (d1 << 6)
        | (alpha_b1 << 3)
        | alpha_d1
}

const LEVELS: u64 = 1 << 48;
const DETAIL: u64 = 1 << 50;
const BILERP0: u64 = 1 << 43;
const SCALED: [u16; 8] = [0x8001; 8];

fn textured(modes: u64, combine: u64) -> Vec<u16> {
    let mut rdram = vec![0; 0x200];
    for pixel in rdram[0x100..0x120].chunks_mut(2) {
        pixel.copy_from_slice(&[0xF8, 0x01]);
    }
    let commands = [
        scissor(0, 0, 4, 4),
        (0x2F << 56) | modes | NO_DITHERING | BILERP0,
        color_image(2, 4, 0),
        (0x3D << 56) | (2 << 51) | (3 << 32) | 0x100,
        (0x35 << 56) | (2 << 51) | (1 << 41),
        (0x34 << 56) | (12 << 12) | 12,
        combine,
        RED,
        (0x24 << 56) | (16 << 44) | (8 << 32),
        (0x200 << 16) | 0x200,
    ];
    draw(&commands, &mut rdram);
    rdram[..16]
        .chunks(2)
        .map(|pixel| u16::from_be_bytes([pixel[0], pixel[1]]))
        .collect()
}

#[test]
fn scales_one_cycle_texels_by_the_level_of_detail_fraction() {
    let texel0 = combine([8, 8, 31, 7, 7, 7, 7, 3], [1, 8, 13, 7, 7, 7, 7, 3]);
    let texel1 = combine([8, 8, 31, 7, 7, 7, 7, 3], [2, 8, 13, 7, 7, 7, 7, 3]);

    assert_eq!(textured(DETAIL, texel0), SCALED);
    assert_eq!(textured(DETAIL | LEVELS, texel0), SCALED);
    assert_eq!(textured(DETAIL | LEVELS, texel1), SCALED);
    assert_eq!(textured(0, texel1), [0xF801; 8]);
}

#[test]
fn scales_two_cycle_texels_by_the_level_of_detail_fraction() {
    let scaled = combine([1, 8, 13, 7, 7, 7, 7, 3], [8, 8, 31, 0, 7, 7, 7, 0]);
    let modes = (TWO_CYCLE << 52) | DETAIL;

    assert_eq!(textured(modes, scaled), SCALED);
    assert_eq!(textured(modes | LEVELS, scaled), SCALED);
}

#[test]
fn loads_texture_blocks() {
    let mut rdram = [0; 0x20];
    rdram[0x10..0x18].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    let rdram = Cells::from(&rdram[..]);
    let mut rdp = Rdp::default();
    for word in [
        (0x3D << 56) | (1 << 51) | (7 << 32) | 0x10,
        (0x35 << 56) | (1 << 51),
        (0x33 << 56) | (7 << 12) | 0x800,
    ] {
        rdp.push(word, &rdram);
    }

    assert_eq!(rdp.tmem.texel(&rdp.tiles[0], 5, 0), [6; 4]);
}

#[test]
fn passes_texels_through_without_level_of_detail() {
    let one = combine([8, 8, 31, 7, 7, 7, 7, 3], [8, 8, 31, 2, 7, 7, 7, 3]);
    let two = combine([8, 8, 31, 1, 7, 7, 7, 3], [8, 8, 31, 0, 7, 7, 7, 0]);

    assert_eq!(textured(0, one), [0xF801; 8]);
    assert_eq!(textured(TWO_CYCLE << 52, two), [0xF801; 8]);
}

#[test]
fn saves_and_restores_its_state() {
    let rdram = Cells::new(0x1000);
    let mut rdp = Rdp::default();
    let words = [
        scissor(0, 0, 8, 8),
        cycle(ONE_CYCLE),
        (0x3D << 56) | (2 << 51) | (3 << 32) | 0x100,
        (0x35 << 56) | (2 << 51) | (1 << 41) | (3 << 24),
        (0x34 << 56) | (3 << 24) | (12 << 12) | 12,
        (0x3A << 56) | 0x1122_3344,
        0x0800_0000_0000_0000,
    ];
    for word in words {
        rdp.push(word, &rdram);
    }
    rdp.frame = 0x1234_5678;
    rdp.latches.memory.coverage = 5;
    rdp.latches.past_slope = -3;
    let state = rdp.state();

    let restored = Rdp::restore(vec![1, 2], &state, &rdram);

    assert_eq!(
        state.words,
        [
            words[0],
            words[1],
            words[5],
            words[2],
            words[3],
            (0x32 << 56) | (3 << 24) | (12 << 12) | 12,
            words[6],
        ]
    );
    assert_eq!(restored.state(), state);
    assert_eq!(restored.hidden(), [1, 2]);
    assert_eq!(restored.latches, rdp.latches);
    assert_eq!(restored.frame, rdp.frame);
    assert_eq!(restored.tmem, rdp.tmem);
}

#[test]
fn ignores_incomplete_latches() {
    let state = State {
        latches: vec![1],
        ..State::default()
    };

    let restored = Rdp::restore(Vec::new(), &state, &Cells::new(16));

    assert_eq!(restored.latches, Latches::default());
}
