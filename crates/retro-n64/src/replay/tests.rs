use super::*;
use crate::{Bus, RamSize, bus::tests::test_rom};

const DP: u32 = 0x0410_0000;
const FIRST: [u64; 5] = [
    0x2D00_0000_0050_0050,
    0x2F30_0000_0000_0000,
    0x3F10_0003_0000_0000,
    0x3700_0000_AABB_CCDD,
    0x3600_C000_0000_0000,
];
const SECOND: [u64; 2] = [0x3700_0000_1122_3344, 0x3600_4000_0000_0000];

fn run(bus: &mut Bus, base: u32, words: &[u64]) {
    for (index, word) in words.iter().enumerate() {
        bus.write_u64(base + index as u32 * 8, *word);
    }
    bus.write_u32(DP, base);
    bus.write_u32(DP + 4, base + words.len() as u32 * 8);
}

fn show(bus: &mut Bus) {
    for (index, value) in [2, 0, 4, 0, 0, 0, 0, 0, 0, 2, 4, 0, 0x400, 0x400]
        .into_iter()
        .enumerate()
    {
        bus.write_u32(0x0440_0000 + index as u32 * 4, value);
    }
}

fn sample() -> Capture {
    Capture {
        rdram: vec![0; 256],
        hidden: vec![3; 4],
        state: vec![0x2F00_0000_0000_0001],
        tmem: vec![1, 2],
        latches: vec![7, 8],
        frame: 6,
        events: vec![
            Event::Memory(vec![(64, vec![9; 64]), (192, vec![5; 8])]),
            Event::Words(vec![0x3700_0000_0000_0000, 1]),
            Event::Field([4; 16]),
        ],
    }
}

#[test]
fn replays_a_recorded_session_like_the_live_rdp() {
    let mut bus = Bus::new(&test_rom(), RamSize::Expanded);
    show(&mut bus);
    assert!(bus.start_recording());

    run(&mut bus, 0x2000, &FIRST);
    bus.record_field();
    let first = bus.frame();
    bus.write_u32(0x0000_0004, 0x0F0F_0F0F);
    bus.record_field();
    let second = bus.frame();
    run(&mut bus, 0x2100, &SECOND);
    bus.record_field();
    let third = bus.frame();
    let capture = bus.stop_recording().unwrap();

    let decoded = Capture::decode(&capture.encode()).unwrap();
    let mut frames = Vec::new();
    let rdram = decoded.replay(|frame| frames.push(frame));
    let mut deferred = Vec::new();
    let (batched, batches) = decoded.replay_deferred(|frame| deferred.push(frame));

    assert_eq!(decoded, capture);
    assert_eq!(decoded.fields(), 3);
    assert_eq!(frames, [first, second, third]);
    assert_eq!(rdram[..16], bus.rdram_mut().whole()[..16]);
    assert_eq!(deferred, frames);
    assert_eq!(batched, rdram);
    assert_eq!(
        batches,
        Batches {
            count: 2,
            draws: 2,
            states: 2,
            loads: 0
        }
    );
    assert!(matches!(
        decoded.events.as_slice(),
        [
            Event::Words(_),
            Event::Field(_),
            Event::Memory(_),
            Event::Field(_),
            Event::Words(_),
            Event::Field(_)
        ]
    ));
    assert_eq!(bus.stop_recording(), None);
}

#[test]
fn refuses_to_record_a_threaded_rdp() {
    let mut bus = Bus::new(&test_rom(), RamSize::Base);
    bus.spawn_rdp();

    assert!(!bus.start_recording());
    bus.record_field();
    assert_eq!(bus.stop_recording(), None);
}

#[test]
fn replays_fields_without_a_picture() {
    let mut capture = sample();
    capture.events = vec![Event::Field([0; 16])];
    let mut frames = Vec::new();

    capture.replay(|frame| frames.push(frame));

    assert_eq!(frames, [None]);
}

#[test]
fn encodes_and_decodes_every_event() {
    let capture = sample();

    assert_eq!(Capture::decode(&capture.encode()), Ok(capture));
}

#[test]
fn rejects_broken_captures() {
    let bytes = sample().encode();
    let mut unknown = Capture::default().encode();
    unknown.push(9);
    let outside = Capture {
        rdram: vec![0; 64],
        events: vec![Event::Memory(vec![(60, vec![0; 8])])],
        ..Capture::default()
    }
    .encode();

    assert_eq!(Capture::decode(b"N64"), Err(CaptureError::Magic));
    assert_eq!(Capture::decode(b"N64RDP99rest"), Err(CaptureError::Magic));
    for length in [12, 300, bytes.len() - 1] {
        assert_eq!(
            Capture::decode(&bytes[..length]),
            Err(CaptureError::Truncated),
            "{length}"
        );
    }
    assert_eq!(Capture::decode(&unknown), Err(CaptureError::Event(9)));
    assert_eq!(Capture::decode(&outside), Err(CaptureError::Range(60)));
}

#[test]
fn describes_errors() {
    assert_eq!(CaptureError::Magic.to_string(), "not an RDP capture");
    assert_eq!(CaptureError::Truncated.to_string(), "truncated RDP capture");
    assert_eq!(
        CaptureError::Event(9).to_string(),
        "unknown capture event 9"
    );
    assert_eq!(
        CaptureError::Range(0x40).to_string(),
        "memory at 0x40 outside RDRAM"
    );
}

#[test]
fn records_only_changed_blocks_as_merged_runs() {
    let mut rdram = vec![0; 256];
    let mut recorder = Recorder::new(&rdram, &[], State::default());
    rdram[1] = 1;
    rdram[65] = 2;
    rdram[200] = 3;

    recorder.sync(&rdram, 0..256);
    recorder.sync(&rdram, 0..256);
    rdram[255] = 4;
    recorder.sync(&rdram, 250..1000);
    rdram[10] = 5;
    recorder.written(&rdram, 0..16);
    recorder.written(&rdram, 300..400);
    recorder.sync(&rdram, 0..64);
    recorder.field(&rdram, [1; 16], None);
    let capture = recorder.finish();

    let mut merged = vec![0; 128];
    merged[1] = 1;
    merged[65] = 2;
    let mut last = rdram[192..256].to_vec();
    last[8] = 3;
    assert_eq!(
        capture.events,
        [
            Event::Memory(vec![
                (0, merged),
                (192, {
                    let mut block = vec![0; 64];
                    block[8] = 3;
                    block
                })
            ]),
            Event::Memory(vec![(192, last)]),
            Event::Field([1; 16]),
        ]
    );
}

#[test]
fn writes_gpu_checks_for_fill_batches() {
    let capture = Capture {
        rdram: vec![0; 0x400],
        hidden: Vec::new(),
        state: vec![FIRST[0], FIRST[1], FIRST[2]],
        tmem: Vec::new(),
        latches: Vec::new(),
        frame: 0,
        events: vec![
            Event::Memory(vec![(0x200, vec![7; 64])]),
            Event::Words(vec![FIRST[3], FIRST[4]]),
            Event::Field([0; 16]),
            Event::Memory(vec![(0x300, vec![8; 64])]),
            Event::Words(SECOND.to_vec()),
        ],
    };

    let (bytes, batches) = capture.gpu_check();
    let expected = capture.replay(|_| {});

    assert_eq!(batches, 2);
    assert_eq!(&bytes[..8], GPU_MAGIC);
    assert_eq!(bytes[8..12], 0x400u32.to_le_bytes());
    let tail = bytes.len() - 8 - 4 - capture.tmem.len().max(0x1000);
    let hash = u32::from_le_bytes(bytes[tail..tail + 4].try_into().unwrap());
    assert_eq!(hash, fnv(&expected));
    assert_ne!(fnv(&expected), fnv(&capture.rdram));
}

#[test]
fn writes_the_scan_of_each_field() {
    let mut registers = [0; 16];
    registers[0] = 2;
    registers[1] = 0x100;
    registers[9] = 1;
    registers[10] = 2;
    registers[12] = 0x400;
    registers[13] = 0x400;
    let capture = Capture {
        rdram: vec![0; 0x400],
        events: vec![Event::Field(registers)],
        ..Capture::default()
    };

    let (bytes, batches) = capture.gpu_check();

    let words: Vec<u32> = bytes[bytes.len() - 44..]
        .chunks(4)
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
        .collect();
    assert_eq!(batches, 0);
    assert_eq!(
        words,
        [
            1,
            1,
            1,
            2,
            0x100,
            0,
            0,
            0x400,
            0,
            0x400,
            fnv(&[0, 0, 0, 0xFF])
        ]
    );
}

#[test]
fn merges_adjacent_changed_blocks() {
    let before = vec![0; BLOCK * 4];
    let mut after = before.clone();
    after[1] = 1;
    after[BLOCK + 2] = 2;
    after[BLOCK * 3] = 3;

    let runs = differences(&before, &after, 0x40);

    assert_eq!(
        runs,
        vec![
            (0x40, after[..BLOCK * 2].to_vec()),
            (0x40 + BLOCK as u32 * 3, after[BLOCK * 3..].to_vec())
        ]
    );
}

#[test]
fn streams_packets_with_the_cpu_writes_each_command_reads() {
    use crate::stream::tests::decode;

    let mut registers = [0; 16];
    registers[0] = 2;
    registers[1] = 0x100;
    registers[9] = 1;
    registers[10] = 2;
    registers[12] = 0x400;
    registers[13] = 0x400;
    let capture = Capture {
        rdram: vec![0; 0x1000],
        state: vec![FIRST[0], FIRST[1], FIRST[2]],
        events: vec![
            Event::Memory(vec![(0x40, vec![7; 64]), (0x1000, vec![1; 64])]),
            Event::Words(vec![FIRST[3], FIRST[4]]),
            Event::Memory(vec![(0x100, vec![8; 64])]),
            Event::Field(registers),
            Event::Words(SECOND.to_vec()),
            Event::Words(vec![0x2400_0000_0000_0000, 0]),
        ],
        ..Capture::default()
    };

    let records = decode(&capture.stream());

    let packets: Vec<_> = records.iter().filter_map(|record| record.batch()).collect();
    let fields: Vec<_> = records.iter().filter_map(|record| record.field()).collect();
    assert_eq!(packets.len(), 3);
    assert_eq!(packets[0].uploads, [(0x40, vec![7; 64])]);
    assert_eq!(packets[1].uploads, [(0x100, vec![8; 64])]);
    assert!(packets[1].words[1].is_empty());
    assert_eq!(packets[2].words[1].len(), packets[0].words[1].len() * 2);
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0][..5], [1, 1, 2, 0x100, 0]);
}
