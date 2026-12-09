use super::*;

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
    let mut rdp = Rdp::default();
    commands.iter().map(|word| rdp.push(*word, rdram)).collect()
}

#[test]
fn fills_16_bit_pixels_inside_the_scissor() {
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

    let row = [0, 0, 0x22, 0x22, 0x11, 0x11, 0x22, 0x22];
    assert_eq!(rdram[..8], row);
    assert_eq!(rdram[8..16], row);
    assert_eq!(rdram[16..], [0; 16]);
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
        [false, true]
    );
}

#[test]
fn consumes_every_word_of_long_commands() {
    let mut rdram = vec![0; 8];
    let fill = fill_rectangle(3, 0, 0, 0);
    let mut commands = vec![
        scissor(0, 0, 8, 8),
        cycle(FILL),
        color_image(2, 4, 0),
        fill_color(u64::from(u32::MAX)),
    ];
    for (command, length) in [
        (0x08, 4),
        (0x0F, 22),
        (0x0C, 12),
        (0x0A, 12),
        (0x09, 6),
        (0x24, 2),
    ] {
        commands.push(command << 56);
        commands.extend(std::iter::repeat_n(fill, length - 1));
    }

    let syncs = draw(&commands, &mut rdram);

    assert_eq!(rdram, [0; 8]);
    assert!(syncs.iter().all(|sync| !sync));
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
            ".####...", ".###....", ".##.....", ".#......", "........", "........", "........",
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
            "........", "..###...", "....#...", "....#...", "........", "........", "........",
            "........"
        ]
    );
}

#[test]
fn draws_triangles_only_in_fill_mode_for_now() {
    let commands = [
        &[scissor(0, 0, 8, 8), cycle(1)][..],
        &triangle(true, [20, 0, 1], [(5.0, -1.0), (1.0, 0.0), (0.0, 0.0)]),
    ]
    .concat();

    assert!(render(&commands).iter().all(|row| row == "........"));
}
