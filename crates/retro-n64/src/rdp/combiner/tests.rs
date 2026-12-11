use super::*;

fn inputs() -> Inputs {
    Inputs {
        combined: [1, 2, 3, 4],
        texel0: [5, 6, 7, 8],
        texel1: [9, 10, 11, 12],
        primitive: [0x80, 0x40, 0x20, 0xFF],
        shade: [0xFF, 0xFF, 0xFF, 0x80],
        environment: [13, 14, 15, 16],
        noise: 17,
        key_center: [18, 19, 20, 21],
        key_scale: [22, 23, 24, 25],
        k4: 26,
        k5: 27,
        lod_fraction: 28,
        primitive_lod_fraction: 29,
    }
}

#[test]
fn decodes_both_cycles_of_the_combine_mode() {
    let word = (1 << 52)
        | (3 << 47)
        | (5 << 44)
        | (7 << 41)
        | (8 << 37)
        | (10 << 32)
        | (2 << 28)
        | (9 << 24)
        | (3 << 21)
        | (5 << 18)
        | (4 << 15)
        | (6 << 12)
        | (1 << 9)
        | (2 << 6)
        | (4 << 3)
        | 6;

    assert_eq!(
        Combine::decode(word),
        Combine([
            Stage {
                rgb: [1, 2, 3, 4],
                alpha: [5, 6, 7, 1],
            },
            Stage {
                rgb: [8, 9, 10, 2],
                alpha: [3, 4, 5, 6],
            },
        ])
    );
}

#[test]
fn selects_the_rgb_inputs() {
    let inputs = inputs();

    assert_eq!(
        (0..9).map(|code| inputs.rgb_a(code)[1]).collect::<Vec<_>>(),
        [2, 6, 10, 0x40, 0xFF, 14, ONE, 17, 0]
    );
    assert_eq!(
        (0..9).map(|code| inputs.rgb_b(code)[1]).collect::<Vec<_>>(),
        [2, 6, 10, 0x40, 0xFF, 14, 19, 26, 0]
    );
    assert_eq!(
        (0..17)
            .map(|code| inputs.rgb_c(code)[1])
            .collect::<Vec<_>>(),
        [
            2, 6, 10, 0x40, 0xFF, 14, 23, 4, 8, 12, 0xFF, 0x80, 16, 28, 29, 27, 0
        ]
    );
    assert_eq!(
        (0..8).map(|code| inputs.rgb_d(code)[1]).collect::<Vec<_>>(),
        [2, 6, 10, 0x40, 0xFF, 14, ONE, 0]
    );
}

#[test]
fn selects_the_alpha_inputs() {
    let inputs = inputs();

    assert_eq!(
        (0..8).map(|code| inputs.alpha(code)).collect::<Vec<_>>(),
        [4, 8, 12, 0xFF, 0x80, 16, ONE, 0]
    );
    assert_eq!(
        [0, 1, 6, 7].map(|code| inputs.alpha_c(code)),
        [28, 8, 29, 0]
    );
}

#[test]
fn extends_and_clamps_nine_bit_values() {
    assert_eq!(extend(0x17F), 0x17F);
    assert_eq!(extend(0x180), -0x80);
    assert_eq!([0x7F, 0xFF, 0x100, 0x180].map(clamp), [0x7F, 0xFF, 0xFF, 0]);
}

#[test]
fn evaluates_the_combiner_equation() {
    let stage = Stage {
        rgb: [3, 8, 4, 7],
        alpha: [3, 7, 4, 7],
    };

    assert_eq!(evaluate(&stage, &inputs()), [0x8000, 0x4040, 0x2060, 0x80]);
}

#[test]
fn derives_the_chroma_key_alpha() {
    assert_eq!(key_alpha([0x18, 8, 0x1FFF0, 0], [2, 2, 2]), 16);
    assert_eq!(key_alpha([0; 4], [0x20; 3]), 0xFF);
    assert_eq!(key_alpha([0x100, 0, 0, 0], [0; 3]), 0);
}
