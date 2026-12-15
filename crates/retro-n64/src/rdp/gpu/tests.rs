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

#[test]
fn keeps_only_fill_draws() {
    let mut words = COMMANDS.to_vec();
    words.extend([
        (0x36 << 56) | (12 << 44) | (4 << 32) | (4 << 12),
        (0x3D << 56) | (2 << 51) | (3 << 32) | 0x100,
        (0x35 << 56) | (2 << 51) | (1 << 41),
        (0x34 << 56) | (12 << 12) | 12,
    ]);
    let mut batch = record(&words);
    assert_eq!(batch.draws(), 4);
    assert_eq!(batch.ops.len(), 5);
    assert_eq!(batch.encode().draws.len(), 4 * DRAW_WORDS);

    batch.retain_supported();

    assert_eq!(batch.draws(), 3);
    assert_eq!(batch.ops.len(), 3);
}

#[test]
fn encodes_draws_spans_and_passes() {
    let batch = record(&COMMANDS);

    let gpu = batch.encode();

    assert_eq!(gpu.states.len(), batch.states.len() * STATE_WORDS);
    assert_eq!(gpu.draws.len(), 3 * DRAW_WORDS);
    assert_eq!(gpu.spans.len() % SPAN_WORDS, 0);
    assert_eq!(gpu.passes, vec![0, 2, 1, 0, 3, 1, 2, 1, 1, 1, 2, 2]);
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
