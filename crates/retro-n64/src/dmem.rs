use std::ops::{Deref, DerefMut};

pub(crate) const SIZE: usize = 0x1000;
pub(crate) const ENTRIES_PER_STEP: usize = 5;
const MASK: u32 = SIZE as u32 - 1;
const WORD: u32 = !3;
const INITIAL_ENTRIES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Dmem {
    bytes: Box<[u8; SIZE]>,
    journal: Vec<u64>,
    length: u32,
    recording: bool,
}

pub(crate) struct Journal {
    pub bytes: *mut u8,
    pub entries: *mut u64,
    pub capacity: usize,
    pub length: *mut u32,
    pub stride: u32,
}

impl Default for Dmem {
    fn default() -> Self {
        Self {
            bytes: Box::new([0; SIZE]),
            journal: Vec::new(),
            length: 0,
            recording: false,
        }
    }
}

impl Dmem {
    pub(crate) fn byte(&self, address: u32) -> u8 {
        self.bytes[(address & MASK) as usize]
    }

    pub(crate) fn set_byte(&mut self, address: u32, value: u8) {
        let offset = address & MASK;
        if self.recording {
            self.journal_word(offset & WORD);
        }
        self.bytes[offset as usize] = value;
    }

    pub(crate) fn record(&mut self) {
        self.recording = true;
    }

    pub(crate) fn rewind(&mut self) {
        let length = std::mem::take(&mut self.length) as usize;
        for &entry in self.journal[..length].iter().rev() {
            let offset = (entry as u32 & MASK & WORD) as usize;
            let old = ((entry >> 32) as u32).to_le_bytes();
            self.bytes[offset..offset + 4].copy_from_slice(&old);
        }
    }

    pub(crate) fn settle(&mut self) {
        self.recording = false;
        self.length = 0;
    }

    pub(crate) fn journal(&mut self, steps: usize) -> Journal {
        let needed = self.length as usize + steps * ENTRIES_PER_STEP;
        if self.journal.len() < needed {
            self.journal.resize(needed.next_power_of_two(), 0);
        }
        Journal {
            bytes: self.bytes.as_mut_ptr(),
            entries: self.journal.as_mut_ptr(),
            capacity: self.journal.len(),
            length: &raw mut self.length,
            stride: u32::from(self.recording),
        }
    }

    fn journal_word(&mut self, offset: u32) {
        let length = self.length as usize;
        if length > 0 && self.journal[length - 1] as u32 == offset {
            return;
        }
        if length == self.journal.len() {
            self.journal.resize((2 * length).max(INITIAL_ENTRIES), 0);
        }
        let start = offset as usize;
        let old = u32::from_le_bytes(self.bytes[start..start + 4].try_into().unwrap());
        self.journal[length] = u64::from(offset) | (u64::from(old) << 32);
        self.length += 1;
    }
}

impl Deref for Dmem {
    type Target = [u8; SIZE];

    fn deref(&self) -> &Self::Target {
        &self.bytes
    }
}

impl DerefMut for Dmem {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_addresses_into_its_four_kilobytes() {
        let mut dmem = Dmem::default();

        dmem.set_byte(0x1003, 0xAB);

        assert_eq!(dmem.byte(0x0003), 0xAB);
        assert_eq!(dmem[3], 0xAB);
    }

    #[test]
    fn rewinds_the_words_it_recorded() {
        let mut dmem = Dmem::default();
        dmem.set_byte(0x10, 1);

        dmem.record();
        dmem.set_byte(0x10, 2);
        dmem.set_byte(0x11, 3);
        dmem.set_byte(0x14, 4);
        dmem.set_byte(0x10, 5);
        dmem.rewind();
        dmem.settle();
        dmem.set_byte(0x12, 6);
        dmem.rewind();

        assert_eq!(dmem[0x10..0x15], [1, 0, 6, 0, 0]);
    }

    #[test]
    fn grows_its_journal_as_it_records() {
        let mut dmem = Dmem::default();
        dmem.record();

        for address in (0..SIZE as u32).step_by(4) {
            dmem.set_byte(address, 0xFF);
        }
        dmem.rewind();

        assert!(dmem.iter().all(|&byte| byte == 0));
    }

    #[test]
    fn hands_out_a_journal_with_room_for_the_steps() {
        let mut dmem = Dmem::default();

        let idle = dmem.journal(3);
        assert_eq!(idle.stride, 0);
        dmem.record();
        dmem.set_byte(8, 1);
        let journal = dmem.journal(1000);

        assert_eq!(journal.stride, 1);
        assert_eq!(unsafe { *journal.length }, 1);
        assert_eq!(unsafe { *journal.entries }, 8);
        assert!(dmem.journal.len() > 1000 * ENTRIES_PER_STEP);
        assert_eq!(journal.bytes, dmem.bytes.as_mut_ptr());
    }
}
