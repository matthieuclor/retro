use super::*;
use crate::{Rdp, rdram::Cells};

const IMAGE_A: u64 = (0x3F << 56) | (2 << 51) | (7 << 32) | 0x100;
const IMAGE_B: u64 = (0x3F << 56) | (2 << 51) | (7 << 32) | 0x200;
const COMMANDS: [u64; 9] = [
    (0x2D << 56) | (32 << 12) | 32,
    (0x2F << 56) | (3 << 52),
    IMAGE_A,
    (0x37 << 56) | 0x1234_5678,
    (0x36 << 56) | (12 << 44) | (4 << 32) | (4 << 12),
    (0x36 << 56) | (100 << 44) | (4 << 32) | (80 << 12),
    IMAGE_B,
    (0x36 << 56) | (8 << 44) | (8 << 32) | (4 << 12) | 4,
    (0x2F << 56) | (1 << 52),
];

fn record(words: &[u64]) -> Batch {
    let cells = Cells::from(vec![0; 0x400].as_slice());
    let mut rdp = Rdp::default();
    rdp.defer();
    words.iter().for_each(|&word| {
        rdp.push(word, &cells);
    });
    rdp.take_batch()
}

const TEXTURE_RECTANGLE: [u64; 2] = [(0x24 << 56) | (16 << 44) | (8 << 32), (0x200 << 16) | 0x200];

fn load_from(address: u64) -> [u64; 3] {
    [
        (0x3D << 56) | (2 << 51) | (3 << 32) | address,
        (0x35 << 56) | (2 << 51) | (1 << 41),
        (0x34 << 56) | (12 << 12) | 12,
    ]
}

#[test]
fn isolates_draws_that_need_the_previous_pixel() {
    let rectangle = (0x36 << 56) | (60 << 44) | (8 << 32) | (4 << 12);
    let words = [
        (0x2D << 56) | (160 << 12) | 160,
        COMMANDS[2],
        0x3C << 56,
        0x2F << 56,
        (0x36 << 56) | (400 << 44) | (8 << 32) | (300 << 12),
        rectangle,
        (0x3C << 56) | 0x00FF_FFFF_FFFF_FFFF,
        rectangle,
        (0x2F << 56) | (1 << 52) | (1 << 30),
        rectangle,
        (0x2F << 56) | (1 << 52),
        rectangle,
    ];
    let batch = record(&words);

    let gpu = batch.encode();

    let modes: Vec<u32> = gpu.passes.chunks(PASS_WORDS).map(|pass| pass[6]).collect();
    assert_eq!(modes, vec![1, 1, 0, 1, 0]);
    assert_eq!(gpu.passes[7], 0);
    let pass = &gpu.passes[2 * PASS_WORDS..3 * PASS_WORDS];
    let base = pass[7] as usize;
    let columns = ((pass[4] - pass[2]) / BIN_SIZE + 1) as usize;
    assert!(columns > 1);
    assert_eq!(gpu.bins[base + 1] - gpu.bins[base], 1);
    assert_eq!(gpu.bins[gpu.bins[base] as usize], 2);
}

#[test]
fn hoists_loads_until_one_reads_a_drawn_image() {
    let mut words = COMMANDS[..4].to_vec();
    words.extend(load_from(0x3000));
    words.push(COMMANDS[4]);
    words.extend(load_from(0x3000));
    words.push((0x2F << 56) | (2 << 52));
    words.extend(TEXTURE_RECTANGLE);
    words.extend(load_from(0x100));
    words.extend(TEXTURE_RECTANGLE);
    let batch = record(&words);

    let gpu = batch.encode();

    assert_eq!(gpu.segments, vec![0, 2, 0, 1, 2, 1, 1, 1]);
    assert_eq!(gpu.loads.len(), 3 * LOAD_WORDS);
    assert_eq!(gpu.loads[3], 0x3000);
    assert_eq!(gpu.loads[2 * LOAD_WORDS + 3], 0x100);
    let slots: Vec<u32> = gpu.draws.chunks(DRAW_WORDS).map(|draw| draw[35]).collect();
    assert_eq!(slots, vec![1, 2, 3]);
    assert_eq!(gpu.passes.len(), 2 * PASS_WORDS);
}

#[test]
fn encodes_draws_spans_and_passes() {
    let batch = record(&COMMANDS);

    let gpu = batch.encode();

    assert_eq!(gpu.states.len(), batch.states.len() * STATE_WORDS);
    assert_eq!(gpu.draws.len(), 3 * DRAW_WORDS);
    assert_eq!(gpu.spans.len() % SPAN_WORDS, 0);
    assert_eq!(
        gpu.passes,
        vec![0, 2, 1, 0, 3, 1, 0, 0, 2, 1, 1, 1, 2, 2, 0, 3]
    );
    assert_eq!(gpu.bins, vec![2, 3, 0, 5, 6, 2]);
    assert_eq!(gpu.segments, vec![0, 0, 0, 2]);
    assert!(gpu.loads.is_empty());
    let clipped = &gpu.draws[DRAW_WORDS..2 * DRAW_WORDS];
    let first = clipped[4] as usize * SPAN_WORDS;
    let rows = clipped[3] as usize;
    assert!(rows > 0);
    assert!(
        gpu.spans[first..first + rows * SPAN_WORDS]
            .chunks(SPAN_WORDS)
            .all(|span| span[0] == 0)
    );
    let state = gpu.draws[0] as usize * STATE_WORDS;
    assert_eq!(gpu.states[state + 8], 0x100);
    assert_eq!(gpu.states[state + 13], 0x1234_5678);
}

#[test]
fn encodes_nothing_for_an_empty_batch() {
    assert_eq!(Batch::default().encode(), GpuBatch::default());
}

#[test]
fn encodes_every_load_kind() {
    let mut words = load_from(0x3000).to_vec();
    words.push((0x33 << 56) | (12 << 12) | 12);
    words.push((0x30 << 56) | (12 << 12) | 12);
    let batch = record(&words);

    let gpu = batch.encode();

    let kinds: Vec<u32> = gpu.loads.chunks(LOAD_WORDS).map(|load| load[0]).collect();
    assert_eq!(kinds, vec![0, 1, 2]);
    assert_eq!(gpu.segments, vec![0, 3, 0, 0]);
}
