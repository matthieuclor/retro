use super::*;
use crate::rdram::Cells;

fn image(size: u32, format: u32) -> Image {
    Image {
        address: 0,
        width: 4,
        size,
        format,
    }
}

#[test]
fn marks_hidden_bits_clean_until_written() {
    let rdram = [0, 1, 0, 0];
    let mut hidden = vec![0; 7];
    let rdram = Cells::from(&rdram[..]);
    let mut memory = Memory::new(&rdram, &mut hidden);

    assert_eq!(memory.read16(0), (1, 3));
    memory.write16(1, 0, 2);
    assert_eq!(memory.read16(1), (0, 2));
    assert_eq!(hidden.len(), 2);

    let mut hidden = vec![CLEAN; 2];
    Memory::new(&rdram, &mut hidden);
    assert_eq!(hidden, [CLEAN; 2]);
}

#[test]
fn ignores_accesses_outside_rdram() {
    let rdram = [0xAA; 4];
    let mut hidden = Vec::new();
    let rdram = Cells::from(&rdram[..]);
    let mut memory = Memory::new(&rdram, &mut hidden);

    memory.write8(4, 1);
    memory.write16(2, 1, 1);
    memory.write32(1, 1, [1, 1]);

    assert_eq!(memory.read8(4), 0);
    assert_eq!(memory.read16(2), (0, 0));
    assert_eq!(memory.read32(1), 0);
    assert_eq!(memory.read32(0), 0xAAAA_AAAA);
    assert_eq!(hidden, [CLEAN; 2]);
}

#[test]
fn fills_pixels_of_every_size() {
    let rdram = [0; 16];
    let mut hidden = Vec::new();
    let rdram = Cells::from(&rdram[..]);
    let mut memory = Memory::new(&rdram, &mut hidden);

    image(0, RGBA).fill(&mut memory, 0, 0xFFFF_FFFF);
    image(1, RGBA).fill(&mut memory, 1, 0x1122_3344);
    image(2, RGBA).fill(&mut memory, 2, 0x5501_6602);
    image(2, RGBA).fill(&mut memory, 3, 0x5501_6602);
    image(3, RGBA).fill(&mut memory, 2, 0x0001_0000);
    image(3, RGBA).fill(&mut memory, 3, 0x0000_0001);

    assert_eq!(
        rdram.to_vec(),
        [
            0, 0x22, 0, 0, 0x55, 0x01, 0x66, 0x02, 0, 1, 0, 0, 0, 0, 0, 1
        ]
    );
    assert_eq!(hidden, [CLEAN, CLEAN, 3, 0, 3, 0, 0, 3]);
}

#[test]
fn reads_pixels_of_every_size() {
    let rdram = [0x12, 0x34, 0xF8, 0x3F, 0x80, 0xFF, 0x40, 0xA0];
    let mut hidden = Vec::new();
    let rdram = Cells::from(&rdram[..]);
    let memory = Memory::new(&rdram, &mut hidden);
    let previous = [1, 2, 3];
    let full = Read {
        color: previous,
        alpha: 0xE0,
        coverage: 7,
    };

    assert_eq!(
        image(0, RGBA).read(&memory, 0, true, previous),
        Read {
            color: [0; 3],
            ..full
        }
    );
    assert_eq!(
        image(1, RGBA).read(&memory, 1, true, previous),
        Read {
            color: [0x34; 3],
            ..full
        }
    );
    assert_eq!(image(1, RGBA).read(&memory, 1, false, previous), full);
    assert_eq!(
        image(2, RGBA).read(&memory, 1, true, previous),
        Read {
            color: [0xF8, 0, 0xF8],
            alpha: 0xE0,
            coverage: 7,
        }
    );
    assert_eq!(
        image(2, 4).read(&memory, 2, true, previous),
        Read {
            color: [0x80; 3],
            alpha: 0xE0,
            coverage: 7,
        }
    );
    assert_eq!(
        image(3, RGBA).read(&memory, 1, true, previous),
        Read {
            color: [0x80, 0xFF, 0x40],
            alpha: 0xA0,
            coverage: 5,
        }
    );
}

#[test]
fn writes_pixels_of_every_size() {
    let rdram = [0xFF; 16];
    let mut hidden = Vec::new();
    let rdram = Cells::from(&rdram[..]);
    let mut memory = Memory::new(&rdram, &mut hidden);
    let color = [0xFF, 0x81, 0x0F];

    image(0, RGBA).write(&mut memory, 0, color, 7);
    image(1, RGBA).write(&mut memory, 2, color, 7);
    image(1, RGBA).write(&mut memory, 3, color, 7);
    image(2, RGBA).write(&mut memory, 2, color, 6);
    image(2, 4).write(&mut memory, 3, color, 5);
    image(3, RGBA).write(&mut memory, 2, color, 7);

    assert_eq!(
        rdram.to_vec(),
        [
            0, 0xFF, 0xFF, 0x81, 0xFC, 0x03, 0xFF, 0xA0, 0xFF, 0x81, 0x0F, 0xE0, 0xFF, 0xFF, 0xFF,
            0xFF
        ]
    );
    assert_eq!(hidden, [CLEAN, CLEAN, 2, 0, 3, 0, CLEAN, CLEAN]);
}

#[test]
fn computes_the_final_coverage() {
    assert_eq!(final_coverage(CLAMP, true, 5, 4), 7);
    assert_eq!(final_coverage(CLAMP, true, 2, 3), 5);
    assert_eq!(final_coverage(CLAMP, false, 0, 3), 7);
    assert_eq!(final_coverage(CLAMP, false, 3, 3), 2);
    assert_eq!(final_coverage(WRAP, true, 5, 4), 1);
    assert_eq!(final_coverage(FULL, true, 1, 1), 7);
    assert_eq!(final_coverage(3, true, 1, 4), 4);
}

#[test]
fn selects_dither_patterns() {
    let mut random = || 0x1FF;

    assert_eq!(dither_values(0, 1, 0, 0, &mut random), (6, 6));
    assert_eq!(dither_values(5, 1, 2, 0, &mut random), (7, 0));
    assert_eq!(dither_values(10, 1, 0, 0x1C0, &mut random), (0x1FF, 7));
    assert_eq!(dither_values(15, 1, 0, 0, &mut random), (7, 0));
}

#[test]
fn rounds_channels_up_below_the_dither_threshold() {
    assert_eq!(dither(0, [0x0B, 0x0F, 0xFC], 3), [0x0B, 0x10, 0xFF]);
    assert_eq!(dither(2, [0x0B, 0x0B, 0x0B], 0o321), [0x10, 0x10, 0x0B]);
}

#[test]
fn copies_bytes_and_cleans_odd_hidden_bits() {
    let rdram = [0; 4];
    let mut hidden = vec![3; 2];
    let rdram = Cells::from(&rdram[..]);
    let mut memory = Memory::new(&rdram, &mut hidden);

    memory.copy8(0, 0x12);
    memory.copy8(3, 0x34);
    memory.copy8(4, 0x56);

    assert_eq!(rdram.to_vec(), [0x12, 0, 0, 0x34]);
    assert_eq!(hidden, [3, CLEAN]);
}
