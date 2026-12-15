use super::super::{
    Modes,
    combiner::{Combine, Stage},
    framebuffer::{Image, Read},
};
use super::*;
use crate::rdram::Cells;

const PRIMITIVE: Stage = Stage {
    rgb: [8, 8, 31, 3],
    alpha: [7, 7, 7, 3],
};
const NO_DITHERING: u64 = 0xF << 36;

fn rdp(modes: u64) -> Rdp {
    Rdp {
        modes: Modes(modes),
        combine: Combine([PRIMITIVE; 2]),
        color_image: Image {
            address: 0,
            width: 4,
            size: 2,
            format: 0,
        },
        depth_image: 0x10,
        ..Rdp::default()
    }
}

fn bit(index: u32) -> u64 {
    1 << index
}

fn mux(cycle: u32, input: u32, value: u64) -> u64 {
    value << (30 - 4 * input - 2 * cycle)
}

fn gradients() -> Gradients {
    Gradients {
        step: [0; ATTRIBUTES],
        correct_x: [0; ATTRIBUTES],
        correct_y: [0; ATTRIBUTES],
        slope: 0,
        encoded: 0,
    }
}

fn full() -> Coverage {
    Coverage {
        count: 8,
        center: true,
        ..Coverage::default()
    }
}

fn pass(blend: bool, wrapped: bool) -> Pass {
    Pass { blend, wrapped }
}

#[test]
fn hashes_noise_from_the_pixel_the_frame_and_the_salt() {
    let base = noise(10, 20, 3, 1);

    assert_eq!(noise(10, 20, 3, 1), base);
    assert!((0..0x8000).contains(&base));
    for other in [
        noise(11, 20, 3, 1),
        noise(10, 21, 3, 1),
        noise(10, 20, 4, 1),
        noise(10, 20, 3, 2),
    ] {
        assert_ne!(other, base);
    }
}

#[test]
fn corrects_shade_with_the_coverage_offsets() {
    let mut gradients = gradients();
    gradients.correct_x[1] = 4;
    gradients.correct_y[1] = 8;
    let values = [
        0x00FF_0000,
        0x0080_0000,
        0x0180_0000,
        0x0100_0000,
        0,
        0,
        0,
        0,
    ];
    let partial = Coverage {
        count: 4,
        center: false,
        offset_x: 1,
        offset_y: 2,
    };

    assert_eq!(
        correct_shade(&values, full(), &gradients),
        [0xFF, 0x80, 0, 0xFF]
    );
    assert_eq!(
        correct_shade(&values, partial, &gradients),
        [0xFF, 0x81, 0, 0xFF]
    );
}

#[test]
fn corrects_and_clamps_depth() {
    let mut gradients = gradients();
    gradients.correct_x[DEPTH] = 8;
    let partial = Coverage {
        count: 4,
        center: false,
        offset_x: 1,
        offset_y: 0,
    };

    assert_eq!(correct_depth(0x0200_0000, full(), &gradients), 0x1000);
    assert_eq!(correct_depth(0x0200_0000, partial, &gradients), 0x1000);
    assert_eq!(correct_depth(i32::MIN, full(), &gradients), depth::MAX);
    assert_eq!(correct_depth(0xC000_0000_u32 as i32, full(), &gradients), 0);
}

#[test]
fn advances_attributes_with_wrapping() {
    let mut values = [1, 2, 3, 4, i32::MAX, 0, 0, 0];

    advance(&mut values, &[1, -1, 0, 2, 1, 0, 0, 0], 3);

    assert_eq!(values, [4, -1, 3, 10, i32::MIN + 2, 0, 0, 0]);
}

#[test]
fn keeps_valid_spans_between_the_first_and_last_lines() {
    let span = |y, valid| Span {
        y,
        valid,
        ..Span::default()
    };
    let primitive = Primitive {
        first: 1,
        last: 2,
        spans: vec![
            span(0, true),
            span(1, true),
            span(2, false),
            span(2, true),
            span(3, true),
        ],
        ..Primitive::default()
    };

    assert_eq!(
        rows(&primitive).map(|span| span.y).collect::<Vec<_>>(),
        [1, 2]
    );
}

#[test]
fn needs_noise_for_noise_inputs_or_noise_alpha_dithering() {
    let mut one = rdp(0);
    one.combine.0[0].rgb[0] = NOISE;
    let mut two = rdp(bit(52));
    two.combine.0[0].rgb[0] = NOISE;
    let mut second = rdp(0);
    second.combine.0[1].rgb[0] = NOISE;

    assert!(!one.noise_needed());
    assert!(two.noise_needed());
    assert!(second.noise_needed());
    assert!(rdp(2 << 36).noise_needed());
}

#[test]
fn dithers_with_the_field_line_and_fresh_noise() {
    let mut rdp = rdp(2 << 36);
    rdp.clip.field = true;
    let expected = ((noise(1, 2, 0, 0) & 7) << 6) | 0x20;

    assert_eq!(rdp.dither(1, 2), (2, (expected >> 6) & 7));
    assert_eq!(rdp.inputs.noise, expected);
    assert_eq!(rdp.position, (1, 2));
    assert_eq!(self::rdp(0).dither(1, 0), (6, 6));
}

#[test]
fn dithers_color_with_noise() {
    assert_eq!(rdp(8 << 36).dither(0, 0), (noise(0, 0, 0, 1), 0));
}

#[test]
fn combines_the_first_cycle_alpha() {
    let mut rdp = rdp(0);
    rdp.inputs.primitive = [0x10, 0x20, 0x30, 0xFF];
    rdp.inputs.shade[3] = 0x80;

    assert_eq!(rdp.combine_first(1, 8), 0xFF);
    assert_eq!(rdp.inputs.combined, [0x10, 0x20, 0x30, 0xFF]);
    assert_eq!(rdp.latches.shade_alpha, 0x81);

    rdp.inputs.primitive[3] = 0x80;
    rdp.inputs.shade[3] = 0xFE;
    assert_eq!(rdp.combine_first(3, 8), 0x83);
    assert_eq!(rdp.latches.shade_alpha, 0xFF);

    rdp.modes = Modes(bit(13));
    assert_eq!(rdp.combine_first(0, 4), 0x80);
    assert_eq!(rdp.combine_first(0, 8), 0xFF);
    rdp.modes = Modes(bit(13) | bit(12));
    assert_eq!(rdp.combine_first(0, 4), 0x40);
}

#[test]
fn combines_the_final_pixel() {
    let mut rdp = rdp(0);
    rdp.inputs.primitive = [0x10, 0x20, 0x30, 0x80];
    let mut count = 8;

    rdp.combine_final(3, &mut count);
    assert_eq!(rdp.latches.pixel, [0x10, 0x20, 0x30, 0x83]);
    assert_eq!(count, 8);

    rdp.inputs.primitive[3] = 0xFF;
    rdp.combine_final(1, &mut count);
    assert_eq!(rdp.latches.pixel[3], 0xFF);
}

#[test]
fn keys_out_colors_near_the_key_center() {
    let mut rdp = rdp(bit(40));
    rdp.inputs.primitive = [0x10, 0x20, 0x30, 0x80];
    rdp.key_width = [0x30A; 3];
    let mut count = 8;

    rdp.combine_final(0, &mut count);

    assert_eq!(rdp.latches.pixel, [0, 0, 0, 0x20]);
}

#[test]
fn scales_coverage_and_alpha_together() {
    let mut rdp = rdp(bit(12));
    rdp.inputs.primitive = [0, 0, 0, 0x80];
    let mut count = 8;

    rdp.combine_final(0, &mut count);
    assert_eq!((count, rdp.latches.pixel[3]), (4, 0x80));

    rdp.modes = Modes(bit(12) | bit(13));
    count = 8;
    rdp.combine_final(0, &mut count);
    assert_eq!((count, rdp.latches.pixel[3]), (4, 0x80));

    rdp.modes = Modes(bit(13));
    count = 4;
    rdp.combine_final(0, &mut count);
    assert_eq!(rdp.latches.pixel[3], 0x80);
    count = 8;
    rdp.combine_final(0, &mut count);
    assert_eq!(rdp.latches.pixel[3], 0xFF);
}

#[test]
fn reads_the_color_image_when_enabled() {
    let rdram = [0xF8, 0x01, 0, 0];
    let mut hidden = Vec::new();
    let rdram = Cells::from(&rdram[..]);
    let memory = Memory::new(&rdram, &mut hidden);

    assert_eq!(
        rdp(bit(6)).read(&memory, 0),
        Read {
            color: [0xF8, 0, 0],
            alpha: 0xE0,
            coverage: 7,
        }
    );
}

#[test]
fn passes_every_pixel_without_depth_compare() {
    let rdram = [0; 32];
    let mut hidden = Vec::new();
    let rdram = Cells::from(&rdram[..]);
    let memory = Memory::new(&rdram, &mut hidden);
    let mut gradients = gradients();
    let mut count = 4;

    let mut plain = rdp(0);
    let result = plain
        .depth_test(&memory, 0, 0, &gradients, &mut count, 3)
        .unwrap();
    assert!(!result.blend && !result.wrapped);
    assert_eq!(
        plain.latches.shift,
        Shift {
            first: 0,
            second: 4
        }
    );

    gradients.encoded = 0xC;
    let mut antialiased = rdp(bit(3));
    let result = antialiased
        .depth_test(&memory, 0, 0, &gradients, &mut count, 4)
        .unwrap();
    assert!(!result.blend && result.wrapped);
    assert_eq!(
        antialiased.latches.past_shift,
        Shift {
            first: 0,
            second: 3
        }
    );
    assert_eq!(antialiased.latches.past_slope, 0xF);

    let result = rdp(bit(14))
        .depth_test(&memory, 0, 0, &gradients, &mut count, 4)
        .unwrap();
    assert!(result.blend);
}

#[test]
fn compares_against_the_depth_buffer() {
    let mut rdram = [0; 32];
    rdram[16] = 0x01;
    let mut hidden = Vec::new();
    let rdram = Cells::from(&rdram[..]);
    let memory = Memory::new(&rdram, &mut hidden);
    let mut gradients = gradients();
    gradients.encoded = 2;
    let mut rdp = rdp(bit(4) | bit(3));
    let mut count = 4;

    let result = rdp
        .depth_test(&memory, 0, 0xF90, &gradients, &mut count, 3)
        .unwrap();
    assert!(result.blend && !result.wrapped);
    assert_eq!(
        rdp.latches.shift,
        Shift {
            first: 2,
            second: 0
        }
    );
    assert_eq!(
        rdp.latches.past_shift,
        Shift {
            first: 2,
            second: 0
        }
    );
    assert!(
        rdp.depth_test(&memory, 0, 0x1100, &gradients, &mut count, 3)
            .is_none()
    );

    rdp.modes = Modes(bit(4) | bit(3) | (1 << 10));
    let result = rdp
        .depth_test(&memory, 0, 0xF90, &gradients, &mut count, 7)
        .unwrap();
    assert!(!result.blend && result.wrapped);
    assert_eq!(count, 3);
}

#[test]
fn compares_alpha_against_the_blend_color_or_noise() {
    let mut compare = rdp(bit(0));
    compare.blend_color[3] = 0x80;
    let mut random = rdp(bit(0) | bit(1));
    random.position = (6, 9);
    random.frame = 2;
    let threshold = noise(6, 9, 2, 2) & 0xFF;

    assert!(rdp(0).alpha_test(0));
    assert!(!compare.alpha_test(0x7F));
    assert!(compare.alpha_test(0x80));
    assert!(random.alpha_test(threshold));
    assert_ne!(threshold, 0);
    assert!(!random.alpha_test(threshold - 1));
}

fn blending(modes: u64) -> Rdp {
    let mut rdp = rdp(modes);
    rdp.latches.pixel = [1, 2, 3, 0x40];
    rdp.latches.blended = [4, 5, 6];
    rdp.latches.memory.color = [7, 8, 9];
    rdp.latches.memory.alpha = 0xA0;
    rdp.latches.shade_alpha = 0x60;
    rdp.blend_color = [10, 11, 12, 13];
    rdp.fog_color = [14, 15, 16, 0x50];
    rdp
}

#[test]
fn selects_the_blender_colors() {
    let colors = (0..4)
        .map(|value| blending(mux(1, M, value)).blender_color(1, M))
        .collect::<Vec<_>>();

    assert_eq!(blending(0).blender_color(0, P), [1, 2, 3]);
    assert_eq!(colors, [[4, 5, 6], [7, 8, 9], [10, 11, 12], [14, 15, 16]]);
}

#[test]
fn selects_the_blender_factors() {
    let factors = (0..4)
        .map(|value| blending(mux(0, A, value) | mux(0, B, value)).factors(0))
        .map(|factors| (factors.first, factors.second, factors.memory))
        .collect::<Vec<_>>();

    assert_eq!(
        factors,
        [
            (0x40, 0xBF, false),
            (0x50, 0xA0, true),
            (0x60, 0xFF, false),
            (0, 0, false)
        ]
    );
}

#[test]
fn blends_or_passes_colors_through_a_cycle() {
    let modes = NO_DITHERING | mux(0, M, 1);
    let blend = blending(modes);
    let expected = blender::blend(
        [1, 2, 3],
        [7, 8, 9],
        blend.factors(0),
        Shift::default(),
        true,
    );

    assert_eq!(
        blending(modes | bit(7)).blend_cycle(0, 0, &pass(true, false)),
        [7, 8, 9]
    );
    assert_eq!(blend.blend_cycle(0, 0, &pass(false, true)), [1, 2, 3]);
    assert_eq!(blend.blend_cycle(0, 0, &pass(true, true)), expected);

    let mut opaque = blending(modes);
    opaque.latches.pixel[3] = 0xFF;
    assert_eq!(opaque.blend_cycle(0, 0, &pass(true, true)), [1, 2, 3]);

    let dithered = blending(mux(0, M, 1) | (3 << 36));
    assert_eq!(
        dithered.blend_cycle(0, 7, &pass(false, true)),
        framebuffer::dither(0, [1, 2, 3], 7)
    );
}

#[test]
fn shows_one_cycle_pixels_by_coverage_or_center() {
    let mut rejected = blending(NO_DITHERING | bit(0));
    rejected.blend_color[3] = 0xFF;
    let mut antialiased = blending(NO_DITHERING | bit(3));
    let mut aliased = blending(NO_DITHERING);
    let pass = pass(false, false);

    assert_eq!(rejected.blend_one(0, &pass, 8, true), None);
    assert_eq!(antialiased.blend_one(0, &pass, 0, true), None);
    assert_eq!(antialiased.blend_one(0, &pass, 1, false), Some([1, 2, 3]));
    assert_eq!(aliased.blend_one(0, &pass, 8, false), None);
    assert_eq!(aliased.blend_one(0, &pass, 0, true), Some([1, 2, 3]));
}

#[test]
fn pipelines_the_two_blender_cycles() {
    let mut rdp = blending(NO_DITHERING | mux(0, M, 1) | mux(1, M, 2));
    rdp.latches.past_shift = Shift {
        first: 1,
        second: 0,
    };
    let expected = blender::blend(
        [1, 2, 3],
        [7, 8, 9],
        rdp.factors(0),
        rdp.latches.past_shift,
        false,
    );

    rdp.blend_first();

    assert_eq!(rdp.latches.blended, expected);
    assert_eq!(rdp.blend_second(0, &pass(false, false)), expected);
}

#[test]
fn writes_color_and_depth() {
    let rdram = [0; 32];
    let mut hidden = Vec::new();
    let rdram = Cells::from(&rdram[..]);
    let mut memory = Memory::new(&rdram, &mut hidden);
    let mut gradients = gradients();
    gradients.encoded = 6;

    rdp(bit(5)).write(
        &mut memory,
        0,
        [0xF8, 0, 0],
        &pass(false, false),
        8,
        0,
        0x1000,
        &gradients,
    );
    rdp(0).write(
        &mut memory,
        1,
        [0xF8, 0, 0],
        &pass(false, false),
        8,
        0,
        0x1000,
        &gradients,
    );

    assert_eq!(memory.read16(0), (0xF801, 3));
    assert_eq!(memory.read16(1), (0xF801, 3));
    assert_eq!(memory.read16(8), (0x101, 2));
    assert_eq!(memory.read16(9), (0, 0));
}
