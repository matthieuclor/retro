use super::*;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Packet {
    pub uploads: Runs,
    pub words: [Vec<u32>; 6],
    pub writes: Vec<u32>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Record {
    Batch(Packet),
    Field([u32; 9]),
}

impl Record {
    pub(crate) fn batch(&self) -> Option<&Packet> {
        match self {
            Self::Batch(packet) => Some(packet),
            Self::Field(_) => None,
        }
    }

    pub(crate) fn field(&self) -> Option<[u32; 9]> {
        match self {
            Self::Batch(_) => None,
            Self::Field(scan) => Some(*scan),
        }
    }
}

pub(crate) fn decode(bytes: &[u8]) -> Vec<Record> {
    let mut words = bytes
        .chunks(4)
        .map(|chunk| u32::from_le_bytes(chunk.try_into().unwrap()));
    let mut cursor = 0;
    let mut records = Vec::new();
    let mut next = |count: usize, cursor: &mut usize| -> Vec<u32> {
        *cursor += count * 4;
        (0..count).map(|_| words.next().unwrap()).collect()
    };
    while cursor < bytes.len() {
        let tag = next(1, &mut cursor)[0];
        if tag == FIELD_RECORD {
            records.push(Record::Field(next(9, &mut cursor).try_into().unwrap()));
            continue;
        }
        let mut packet = Packet::default();
        for _ in 0..next(1, &mut cursor)[0] {
            let start = next(1, &mut cursor)[0];
            let length = next(1, &mut cursor)[0] as usize;
            let data = next(length / 4, &mut cursor)
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect();
            packet.uploads.push((start, data));
        }
        for array in &mut packet.words {
            let count = next(1, &mut cursor)[0] as usize;
            *array = next(count, &mut cursor);
        }
        let count = next(1, &mut cursor)[0] as usize;
        packet.writes = next(count, &mut cursor);
        records.push(Record::Batch(packet));
    }
    records
}

#[test]
fn merges_overlapping_write_ranges() {
    let mut stream = Stream::default();

    stream.write(0..8);
    stream.write(4..12);
    stream.write(20..30);
    stream.write(16..20);
    stream.write(40..50);
    stream.write(2..6);
    stream.write(10..17);

    assert_eq!(stream.writes, [40..50, 0..30]);
}

#[test]
fn skips_empty_packets_and_numbers_the_others() {
    let mut stream = Stream::default();

    stream.close(&Batch::default());
    assert_eq!((stream.packet(), stream.take()), (1, Vec::new()));

    stream.uploads.push((0x40, vec![1, 2, 3, 4]));
    stream.write(0..4);
    stream.close(&Batch::default());
    stream.field([1; 9]);

    let packet = Packet {
        uploads: vec![(0x40, vec![1, 2, 3, 4])],
        writes: vec![0, 4],
        ..Packet::default()
    };
    assert_eq!(stream.packet(), 2);
    let records = decode(&stream.take());
    assert_eq!(records, [Record::Batch(packet), Record::Field([1; 9])]);
    assert_eq!((records[0].field(), records[1].batch()), (None, None));
    assert!(stream.take().is_empty());
}
