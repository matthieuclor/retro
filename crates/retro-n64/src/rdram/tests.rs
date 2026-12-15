use super::*;
use crate::rdp::Footprint;

const FILL: [u64; 5] = [
    0x2D00_0000_0050_0050,
    0x2F30_0000_0000_0000,
    0x3F10_0003_0000_0000,
    0x3700_0000_AABB_CCDD,
    0x3600_C000_0000_0000,
];

fn submit(rdram: &mut Rdram, footprint: &mut Footprint, words: &[u64]) {
    for &word in words {
        if let Some(effects) = footprint.push(word) {
            rdram.issue(&effects);
        }
        rdram.queue(word);
    }
    rdram.flush();
}

fn large_fill() -> Vec<u64> {
    vec![
        (0x2D << 56) | (0xFFF << 12) | 0xFFF,
        0x2F30_0000_0000_0000,
        0x3F10_03FF_0000_0000,
        0x3700_0000_1234_5678,
        0x3600_0000_0000_0000 | (0xFFF << 44) | (0x3FF << 32),
        0x0800_0000_0000_0000,
        0,
        0,
        0,
    ]
}

#[test]
fn shares_bytes_through_cells() {
    let cells = Cells::from(&[1, 2, 3][..]);

    assert_eq!(cells.len(), 3);
    assert_eq!(unsafe { cells.bytes(1..3) }, Some(&[2, 3][..]));
    assert_eq!(unsafe { cells.bytes(2..4) }, None);
    unsafe { cells.bytes_mut(0..1) }.unwrap()[0] = 9;
    assert_eq!(cells.to_vec(), [9, 2, 3]);
    assert_eq!(unsafe { cells.bytes_mut(3..4) }, None);
}

#[test]
fn loads_and_stores_inside_its_bounds() {
    let mut rdram = Rdram::new(0x800);

    assert!(rdram.store(0x3FE, [1, 2, 3, 4]));
    assert!(!rdram.store(0x7FE, [1, 2, 3, 4]));
    assert!(!rdram.store(usize::MAX, [1]));

    assert_eq!(rdram.load(0x3FE), Some([1, 2, 3, 4]));
    assert_eq!(rdram.load::<4>(0x7FE), None);
    assert_eq!(rdram.load::<1>(usize::MAX), None);
    assert_eq!(rdram.view(0x3FF..0x401), Some(&[2, 3][..]));
    assert_eq!(rdram.view(0x400..0x400), Some(&[][..]));
    assert_eq!(rdram.view(0x7FF..0x801), None);
    rdram.view_mut(0..2).unwrap().copy_from_slice(&[5, 6]);
    assert_eq!(rdram.whole_mut()[..2], [5, 6]);
    assert_eq!(rdram.cells().len(), 0x800);
}

#[test]
fn settles_inline_commands_as_they_complete() {
    let mut rdram = Rdram::new(0x1000);
    let effects = Effects {
        reads: Some(0..0x10),
        writes: [Some(0x800..0x2000), None],
        sync: false,
        clocks: 0,
    };

    rdram.issue(&effects);
    rdram.complete();
    rdram.queue(0);
    rdram.flush();

    assert_eq!(rdram.load(0x800), Some([0]));
    assert!(rdram.store(0, [1]));
    assert_eq!(rdram.view(0..0x1000).map(<[u8]>::len), Some(0x1000));
    let fence = |table: usize, page: usize| rdram.fences()[table + page].get();
    assert_eq!(
        (
            fence(WRITTEN, 2),
            fence(rdram.touched, 0),
            fence(WRITTEN, 0)
        ),
        (1, 1, 0)
    );
}

#[test]
fn ignores_empty_and_distant_regions() {
    let mut rdram = Rdram::new(0x800);

    rdram.issue(&Effects {
        reads: Some(0x900..0x1000),
        writes: [Some(0x10..0x10), None],
        sync: false,
        clocks: 0,
    });

    assert!(rdram.fences().iter().all(|fence| fence.get() == 0));
}

#[test]
fn waits_for_the_rdp_thread_before_touching_its_memory() {
    let mut rdram = Rdram::new(0x10_0000);
    let mut footprint = Footprint::default();
    rdram.spawn(Box::default());

    submit(&mut rdram, &mut footprint, &large_fill());
    assert_eq!(
        rdram.view(0x7_FFD0..0x7_FFD4),
        Some(&[0x12, 0x34, 0x56, 0x78][..])
    );

    submit(&mut rdram, &mut footprint, &FILL);
    assert!(rdram.store(0, [0]));
    assert_eq!(rdram.load(0), Some([0, 0xBB, 0xCC, 0xDD]));

    submit(&mut rdram, &mut footprint, &FILL);
    rdram.view_mut(1..2).unwrap()[0] = 0;
    assert_eq!(rdram.load(0), Some([0xAA, 0, 0xCC, 0xDD]));
}

#[test]
fn flushes_queued_words_before_waiting() {
    let mut rdram = Rdram::new(0x1000);
    let mut footprint = Footprint::default();
    rdram.spawn(Box::default());
    for &word in &FILL {
        if let Some(effects) = footprint.push(word) {
            rdram.issue(&effects);
        }
        rdram.queue(word);
    }

    assert_eq!(rdram.whole_mut()[..4], [0xAA, 0xBB, 0xCC, 0xDD]);
}

#[test]
fn tracks_pages_written_since_their_last_upload() {
    let mut rdram = Rdram::new(0x1000);
    assert!(rdram.store(0x10, [1, 2]));
    assert!(rdram.track());
    let mut runs = Vec::new();

    rdram.sync(&(0..0x800), 1, &mut runs);
    assert_eq!(runs, [(0, [&[0; 16][..], &[1, 2], &[0; 46]].concat())]);

    runs.clear();
    rdram.sync(&(0..0x800), 2, &mut runs);
    rdram.sync(&(0x900..0x900), 2, &mut runs);
    rdram.sync(&(0x2000..0x3000), 2, &mut runs);
    assert!(runs.is_empty());

    assert!(rdram.store(0x7FF, [3]));
    assert!(rdram.store(0x800, [4]));
    rdram.view_mut(0x440..0x441).unwrap()[0] = 5;
    rdram.sync(&(0x400..0xC00), 3, &mut runs);
    assert_eq!(
        runs,
        [
            (0x440, [&[5][..], &[0; 63]].concat()),
            (0x7C0, [&[0; 63][..], &[3, 4], &[0; 63]].concat())
        ]
    );
    assert!(rdram.load::<1>(0x800).is_some());
}

#[test]
fn writes_back_what_the_gpu_drew_unless_the_cpu_wrote_it_since() {
    let mut rdram = Rdram::new(0x1000);
    rdram.write_back(1, 0, &[9]);
    assert_eq!(rdram.whole()[0], 0);
    assert!(rdram.track());
    rdram.sync(&(0..0x1000), 1, &mut Vec::new());

    assert!(rdram.store(1, [7]));
    assert!(rdram.store(0x500, [8]));
    rdram.sync(&(0x400..0x800), 3, &mut Vec::new());
    rdram.write_back(2, 0, &[1, 2, 3]);
    rdram.write_back(2, 0x3FF, &[4, 5]);
    rdram.write_back(2, 0xFFF, &[6, 6]);
    rdram.write_back(2, 0x2000, &[6]);

    assert_eq!(rdram.whole()[..3], [1, 7, 3]);
    assert_eq!(rdram.whole()[0x3FF..0x401], [4, 0]);
    assert_eq!(rdram.whole()[0xFFF], 6);

    let mut runs = Vec::new();
    rdram.sync(&(0..0x400), 4, &mut runs);
    assert_eq!(runs, [(0, [&[1, 7, 3][..], &[0; 61]].concat())]);
}

#[test]
fn refuses_to_track_beside_the_rdp_thread_and_marks_everything_on_bulk_writes() {
    let mut rdram = Rdram::new(0x800);
    assert!(rdram.track());
    rdram.sync(&(0..0x800), 1, &mut Vec::new());
    rdram.issue(&Effects {
        reads: Some(0..0x800),
        writes: [None, None],
        sync: false,
        clocks: 0,
    });

    rdram.whole_mut()[0x500] = 1;
    let mut runs = Vec::new();
    rdram.sync(&(0..0x800), 2, &mut runs);
    assert_eq!(runs.len(), 1);

    let mut threaded = Rdram::new(0x800);
    threaded.spawn(Box::default());
    assert!(!threaded.track());
}
