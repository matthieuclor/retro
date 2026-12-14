use super::Exception;

pub const ENTRIES: usize = 32;
pub const ENTRY_HI_MASK: u64 = 0xC000_00FF_FFFF_E0FF;
pub const ENTRY_LO_MASK: u64 = 0x3FFF_FFFF;
pub const PAGE_MASK_MASK: u64 = 0x01FF_E000;

const UNMAPPED: u64 = 0xFFFF_FFFF_8000_0000;
const ASID: u64 = 0xFF;
const VPN2: u64 = ENTRY_HI_MASK & !ASID;
const PAGE_OFFSET: u64 = 0x1FFF;
const GLOBAL: u64 = 1;
const VALID: u64 = 1 << 1;
const DIRTY: u64 = 1 << 2;
const PFN_SHIFT: u32 = 6;
const PFN_MASK: u64 = 0xF_FFFF;
const FRAME_SHIFT: u32 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub page_mask: u64,
    pub entry_hi: u64,
    pub entry_lo0: u64,
    pub entry_lo1: u64,
}

impl Default for Entry {
    fn default() -> Self {
        Self {
            page_mask: 0,
            entry_hi: UNMAPPED & ENTRY_HI_MASK,
            entry_lo0: 0,
            entry_lo1: 0,
        }
    }
}

impl Entry {
    fn global(&self) -> bool {
        self.entry_lo0 & self.entry_lo1 & GLOBAL != 0
    }

    fn matches(&self, entry_hi: u64) -> bool {
        let compared = VPN2 & !self.page_mask;
        (self.entry_hi ^ entry_hi) & compared == 0
            && (self.global() || (self.entry_hi ^ entry_hi) & ASID == 0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tlb {
    entries: [Entry; ENTRIES],
}

impl Default for Tlb {
    fn default() -> Self {
        Self {
            entries: [Entry::default(); ENTRIES],
        }
    }
}

impl Tlb {
    pub fn read(&self, index: u64) -> Entry {
        let entry = self.entries[slot(index)];
        let global = u64::from(entry.global());
        Entry {
            entry_hi: entry.entry_hi & !entry.page_mask,
            entry_lo0: entry.entry_lo0 & !GLOBAL | global,
            entry_lo1: entry.entry_lo1 & !GLOBAL | global,
            ..entry
        }
    }

    pub fn write(&mut self, index: u64, entry: Entry) {
        self.entries[slot(index)] = Entry {
            entry_hi: entry.entry_hi & !entry.page_mask,
            ..entry
        };
    }

    pub fn probe(&self, entry_hi: u64) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.matches(entry_hi))
    }

    pub fn writable(&self, address: u64, asid: u64) -> bool {
        self.translate(address, asid, true).is_ok()
    }

    pub fn translate(&self, address: u64, asid: u64, store: bool) -> Result<u32, Exception> {
        let entry_hi = address & VPN2 | asid & ASID;
        let Some(entry) = self.entries.iter().find(|entry| entry.matches(entry_hi)) else {
            return Err(Exception::TlbMiss { store });
        };
        let offset = (entry.page_mask | PAGE_OFFSET) >> 1;
        let lo = if address & (offset + 1) == 0 {
            entry.entry_lo0
        } else {
            entry.entry_lo1
        };
        if lo & VALID == 0 {
            return Err(Exception::TlbInvalid { store });
        }
        if store && lo & DIRTY == 0 {
            return Err(Exception::TlbModification);
        }
        let frame = (lo >> PFN_SHIFT & PFN_MASK) << FRAME_SHIFT;
        Ok((frame & !offset | address & offset) as u32)
    }
}

pub const PAGE_SLOTS: usize = 64;
pub const PAGE_SHIFT: u32 = 12;
pub const PAGE_FRAME: u32 = !0xFFF;
pub const PAGE_VALID: u32 = 1;
pub const PAGE_WRITABLE: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct Pages {
    entries: [[u32; 2]; PAGE_SLOTS],
}

impl Default for Pages {
    fn default() -> Self {
        Self {
            entries: [[0; 2]; PAGE_SLOTS],
        }
    }
}

impl Pages {
    pub fn clear(&mut self) {
        self.entries = [[0; 2]; PAGE_SLOTS];
    }

    pub fn lookup(&self, address: u32, store: bool) -> Option<u32> {
        let [tag, frame] = self.entries[(address >> PAGE_SHIFT) as usize % PAGE_SLOTS];
        let writable = !store || frame & PAGE_WRITABLE != 0;
        (tag == address & PAGE_FRAME | PAGE_VALID && writable)
            .then_some(frame & PAGE_FRAME | address & !PAGE_FRAME)
    }

    pub fn fill(&mut self, address: u32, physical: u32, writable: bool) {
        self.entries[(address >> PAGE_SHIFT) as usize % PAGE_SLOTS] = [
            address & PAGE_FRAME | PAGE_VALID,
            physical & PAGE_FRAME | u32::from(writable),
        ];
    }

    #[cfg(test)]
    pub fn raw(&self) -> &[[u32; 2]; PAGE_SLOTS] {
        &self.entries
    }

    #[cfg(test)]
    pub fn set_raw(&mut self, entries: [[u32; 2]; PAGE_SLOTS]) {
        self.entries = entries;
    }
}

fn slot(index: u64) -> usize {
    (index as usize) % ENTRIES
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE_16K: u64 = 0x6000;

    fn mapped(entry: Entry) -> Tlb {
        let mut tlb = Tlb::default();
        tlb.write(5, entry);
        tlb
    }

    #[test]
    fn misses_everything_after_reset() {
        let tlb = Tlb::default();

        for address in [0, 0x7FFF_F000, 0xFFFF_FFFF_C000_0000] {
            assert_eq!(
                tlb.translate(address, 0, false),
                Err(Exception::TlbMiss { store: false })
            );
        }
        assert_eq!(tlb.read(3), Entry::default());
    }

    #[test]
    fn translates_the_even_and_odd_pages_of_an_entry() {
        let tlb = mapped(Entry {
            page_mask: 0,
            entry_hi: 0x0040_0000 | 7,
            entry_lo0: 0x0001_0000 >> 6 | VALID,
            entry_lo1: 0x0002_0000 >> 6 | VALID | DIRTY,
        });

        assert_eq!(tlb.translate(0x0040_0123, 7, false), Ok(0x0001_0123));
        assert_eq!(tlb.translate(0x0040_1FFC, 7, true), Ok(0x0002_0FFC));
        assert_eq!(
            tlb.translate(0x0040_0123, 7, true),
            Err(Exception::TlbModification)
        );
        assert_eq!(
            tlb.translate(0x0040_0123, 8, false),
            Err(Exception::TlbMiss { store: false })
        );
    }

    #[test]
    fn uses_the_page_mask_for_large_pages() {
        let tlb = mapped(Entry {
            page_mask: PAGE_16K,
            entry_hi: 0xFFFF_FFFF_C000_6000 & ENTRY_HI_MASK,
            entry_lo0: 0x0010_0000 >> 6 | VALID | GLOBAL,
            entry_lo1: 0x0020_0000 >> 6 | GLOBAL,
        });

        assert_eq!(
            tlb.translate(0xFFFF_FFFF_C000_3ABC, 9, false),
            Ok(0x0010_3ABC)
        );
        assert_eq!(
            tlb.translate(0xFFFF_FFFF_C000_4000, 9, true),
            Err(Exception::TlbInvalid { store: true })
        );
        assert_eq!(
            tlb.translate(0x0000_0000_C000_0000, 9, false),
            Err(Exception::TlbMiss { store: false })
        );
    }

    #[test]
    fn reads_back_the_global_bit_into_both_halves() {
        let tlb = mapped(Entry {
            page_mask: PAGE_16K,
            entry_hi: 0x0001_E0FF,
            entry_lo0: 0x41 | GLOBAL,
            entry_lo1: 0x80 | GLOBAL,
        });

        assert_eq!(
            tlb.read(37),
            Entry {
                page_mask: PAGE_16K,
                entry_hi: 0x0001_80FF,
                entry_lo0: 0x41,
                entry_lo1: 0x81,
            }
        );
        assert_eq!(tlb.read(5).entry_lo0, 0x41);

        let partly = mapped(Entry {
            entry_lo1: 0x80,
            ..tlb.read(5)
        });

        assert_eq!(partly.read(5).entry_lo0, 0x40);
    }

    #[test]
    fn probes_the_first_matching_entry() {
        let mut tlb = mapped(Entry {
            page_mask: 0,
            entry_hi: 0x0000_2000 | 3,
            entry_lo0: 0,
            entry_lo1: 0,
        });
        tlb.write(
            9,
            Entry {
                entry_hi: 0x0000_2000 | 4,
                ..Entry::default()
            },
        );

        assert_eq!(tlb.probe(0x0000_2000 | 3), Some(5));
        assert_eq!(tlb.probe(0x0000_2000 | 4), Some(9));
        assert_eq!(tlb.probe(0x0000_4000 | 3), None);
    }

    #[test]
    fn remembers_translated_pages_and_their_write_permission() {
        let mut pages = Pages::default();
        pages.fill(0x0040_1234, 0x0020_1234, false);
        pages.fill(0x0080_2000, 0x0030_2000, true);

        assert_eq!(pages.lookup(0x0040_1FFC, false), Some(0x0020_1FFC));
        assert_eq!(pages.lookup(0x0040_1FFC, true), None);
        assert_eq!(pages.lookup(0x0080_2010, true), Some(0x0030_2010));
        assert_eq!(pages.lookup(0x0044_1234, false), None);
    }
}
