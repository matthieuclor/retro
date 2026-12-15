use super::*;

const COMMANDS: [u64; 15] = [
    (0x2D << 56) | (16 << 12) | 16,
    (0x2F << 56) | (0xF << 36) | (1 << 43),
    (0x3F << 56) | (2 << 51) | (3 << 32),
    (0x3D << 56) | (2 << 51) | (3 << 32) | 0x100,
    (0x35 << 56) | (2 << 51) | (1 << 41),
    (0x34 << 56) | (12 << 12) | 12,
    (0x3C << 56) | (1 << 52) | (31 << 47) | (7 << 15),
    (0x3A << 56) | 0xF800_08FF,
    (0x24 << 56) | (16 << 44) | (8 << 32),
    (0x200 << 16) | 0x200,
    (0x24 << 56) | (16 << 44) | (16 << 32) | (8 << 12),
    (0x200 << 16) | 0x200,
    (0x2F << 56) | (3 << 52),
    (0x37 << 56) | 0x1234_5678,
    (0x36 << 56) | (8 << 44) | (16 << 32) | (4 << 12) | (12),
];

fn memory() -> Vec<u8> {
    let mut rdram = vec![0; 0x200];
    for (index, byte) in rdram[0x100..0x120].iter_mut().enumerate() {
        *byte = 0xF0 | index as u8;
    }
    rdram
}

#[test]
fn executes_a_deferred_batch_like_the_immediate_rdp() {
    let direct = Cells::from(memory().as_slice());
    let mut immediate = Rdp::default();
    COMMANDS.iter().for_each(|&word| {
        immediate.push(word, &direct);
    });
    let cells = Cells::from(memory().as_slice());
    let mut recorder = Rdp::default();
    recorder.defer();
    COMMANDS.iter().for_each(|&word| {
        recorder.push(word, &cells);
    });

    let batch = recorder.take_batch();
    let untouched = cells.to_vec();
    Rdp::default().execute(&batch, &cells);

    assert_eq!(untouched, memory());
    assert_ne!(direct.to_vec(), memory());
    assert_eq!(cells.to_vec(), direct.to_vec());
    assert_eq!(batch.draws(), 3);
    assert_eq!(batch.states.len(), 2);
    assert_eq!(batch.ops.len(), 4);
    assert!(matches!(
        batch.ops[0],
        Op::Load {
            index: 0,
            kind: Load::Tile,
            ..
        }
    ));
    assert!(recorder.take_batch().is_empty());
}

#[test]
fn hands_out_empty_batches_when_not_deferred() {
    let mut rdp = Rdp::default();

    assert_eq!(rdp.take_batch(), Batch::default());
}
