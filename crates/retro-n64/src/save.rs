use crate::flash::{FLASH_BYTES, Flash};

const BLOCK: usize = 8;
const BLANK: u8 = 0xFF;
const INFO: u8 = 0x00;
const RESET_INFO: u8 = 0xFF;
const READ: u8 = 0x04;
const WRITE: u8 = 0x05;
const SRAM_BANK: usize = 0x8000;
const BANK_SHIFT: usize = 18;
const COMMAND_REGISTER: usize = 0x1_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveType {
    Eeprom4K,
    Eeprom16K,
    Sram32K,
    Sram96K,
    Sram128K,
    Flash,
}

impl SaveType {
    pub fn bytes(self) -> usize {
        match self {
            Self::Eeprom4K => 0x200,
            Self::Eeprom16K => 0x800,
            Self::Sram32K => SRAM_BANK,
            Self::Sram96K => 3 * SRAM_BANK,
            Self::Sram128K | Self::Flash => FLASH_BYTES,
        }
    }

    pub(crate) fn eeprom(self) -> bool {
        matches!(self, Self::Eeprom4K | Self::Eeprom16K)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Save {
    kind: SaveType,
    data: Vec<u8>,
    flash: Flash,
}

impl Save {
    pub fn new(kind: SaveType) -> Self {
        Self {
            kind,
            data: vec![BLANK; kind.bytes()],
            flash: Flash::default(),
        }
    }

    pub fn kind(&self) -> SaveType {
        self.kind
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn load(&mut self, bytes: &[u8]) {
        let count = bytes.len().min(self.data.len());
        self.data[..count].copy_from_slice(&bytes[..count]);
    }

    pub(crate) fn respond(&mut self, request: &[u8]) -> Option<Vec<u8>> {
        let identifier = match self.kind {
            SaveType::Eeprom16K => 0xC0,
            _ => 0x80,
        };
        match *request {
            [INFO | RESET_INFO, ..] => Some(vec![0x00, identifier, 0x00]),
            [READ, block, ..] => {
                let start = self.offset(block);
                Some(self.data[start..start + BLOCK].to_vec())
            }
            [WRITE, block, ref bytes @ ..] if bytes.len() >= BLOCK => {
                let start = self.offset(block);
                self.data[start..start + BLOCK].copy_from_slice(&bytes[..BLOCK]);
                Some(vec![0x00])
            }
            _ => None,
        }
    }

    pub(crate) fn read(&self, offset: usize) -> u8 {
        match self.kind {
            SaveType::Flash => self.flash.read(&self.data, offset),
            _ => self.sram(offset).map_or(0, |index| self.data[index]),
        }
    }

    pub(crate) fn write(&mut self, offset: usize, byte: u8) {
        match self.kind {
            SaveType::Flash => self.flash.write(offset, byte),
            _ => {
                if let Some(index) = self.sram(offset) {
                    self.data[index] = byte;
                }
            }
        }
    }

    pub(crate) fn write_word(&mut self, offset: usize, word: u32) {
        if self.kind == SaveType::Flash && offset == COMMAND_REGISTER {
            self.flash.command(&mut self.data, word);
            return;
        }
        for (index, byte) in word.to_be_bytes().into_iter().enumerate() {
            self.write(offset + index, byte);
        }
    }

    fn sram(&self, offset: usize) -> Option<usize> {
        let index = match self.kind {
            SaveType::Sram96K => (offset >> BANK_SHIFT) * SRAM_BANK + offset % SRAM_BANK,
            SaveType::Sram32K | SaveType::Sram128K => offset,
            _ => return None,
        };
        (index < self.data.len()).then_some(index)
    }

    fn offset(&self, block: u8) -> usize {
        (usize::from(block) * BLOCK) % self.data.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_each_eeprom_size() {
        let mut small = Save::new(SaveType::Eeprom4K);
        let mut large = Save::new(SaveType::Eeprom16K);

        assert_eq!(small.respond(&[0x00]), Some(vec![0x00, 0x80, 0x00]));
        assert_eq!(large.respond(&[0xFF]), Some(vec![0x00, 0xC0, 0x00]));
        assert_eq!(small.kind(), SaveType::Eeprom4K);
        assert!(small.kind().eeprom() && !SaveType::Flash.eeprom());
        assert_eq!(large.data().len(), 0x800);
    }

    #[test]
    fn writes_and_reads_eight_byte_blocks() {
        let mut eeprom = Save::new(SaveType::Eeprom16K);
        let mut request = vec![0x05, 0xFF];
        request.extend(1..=8);

        assert_eq!(eeprom.respond(&request), Some(vec![0x00]));
        assert_eq!(eeprom.respond(&[0x04, 0xFF]), Some((1..=8).collect()));
        assert_eq!(eeprom.respond(&[0x04, 0x00]), Some(vec![0xFF; 8]));
        assert_eq!(&eeprom.data()[0x7F8..], &[1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn repeats_the_first_64_blocks_of_a_4k_eeprom() {
        let mut eeprom = Save::new(SaveType::Eeprom4K);
        eeprom.load(&[0x11; 8]);

        assert_eq!(eeprom.respond(&[0x04, 64]), Some(vec![0x11; 8]));
        assert_eq!(eeprom.respond(&[0x04, 0xC0]), Some(vec![0x11; 8]));
    }

    #[test]
    fn loads_only_what_fits() {
        let mut eeprom = Save::new(SaveType::Eeprom4K);

        eeprom.load(&[0x22; 0x400]);

        assert_eq!(eeprom.data(), &[0x22; 0x200]);
    }

    #[test]
    fn times_out_on_unknown_or_short_requests() {
        let mut eeprom = Save::new(SaveType::Eeprom4K);

        assert_eq!(eeprom.respond(&[0x06]), None);
        assert_eq!(eeprom.respond(&[0x04]), None);
        assert_eq!(eeprom.respond(&[0x05, 0x00, 1, 2]), None);
        assert_eq!(eeprom.respond(&[]), None);
    }

    #[test]
    fn sizes_every_save_type() {
        assert_eq!(
            [
                SaveType::Sram32K,
                SaveType::Sram96K,
                SaveType::Sram128K,
                SaveType::Flash
            ]
            .map(SaveType::bytes),
            [0x8000, 0x1_8000, 0x2_0000, 0x2_0000]
        );
    }

    #[test]
    fn reads_and_writes_sram_bytes_and_words() {
        let mut sram = Save::new(SaveType::Sram32K);

        sram.write_word(0x7FFC, 0x1122_3344);
        sram.write(0x8000, 0x55);

        assert_eq!(sram.read(0x7FFD), 0x22);
        assert_eq!(sram.read(0x8000), 0);
        assert_eq!(&sram.data()[0x7FFC..], &[0x11, 0x22, 0x33, 0x44]);
    }

    #[test]
    fn selects_the_banks_of_a_96k_sram_with_address_bits_18_and_19() {
        let mut sram = Save::new(SaveType::Sram96K);

        sram.write(0x4_0010, 0xAA);
        sram.write(0x8_7FFF, 0xBB);
        sram.write(0xC_0000, 0xCC);

        assert_eq!(sram.data()[0x8010], 0xAA);
        assert_eq!(sram.data()[0x1_7FFF], 0xBB);
        assert_eq!(sram.read(0x4_0010), 0xAA);
        assert_eq!(sram.read(0xC_0000), 0);
    }

    #[test]
    fn maps_a_128k_sram_linearly() {
        let mut sram = Save::new(SaveType::Sram128K);

        sram.write(0x1_FFFF, 0x77);

        assert_eq!(sram.read(0x1_FFFF), 0x77);
    }

    #[test]
    fn drives_the_flash_through_its_command_register() {
        let mut flash = Save::new(SaveType::Flash);

        flash.write_word(0x1_0000, 0xB400_0000);
        flash.write_word(0, 0x0102_0304);
        flash.write_word(0x1_0000, 0xA500_0002);
        flash.write_word(0x1_0000, 0xF000_0000);

        assert_eq!(flash.read(0x101), 0x02);
        assert_eq!(&flash.data()[0x100..0x105], &[1, 2, 3, 4, 0xFF]);
    }

    #[test]
    fn has_no_cartridge_bus_access_for_eeproms() {
        let mut eeprom = Save::new(SaveType::Eeprom4K);

        eeprom.write_word(0, 0);

        assert_eq!(eeprom.read(0), 0);
        assert_eq!(eeprom.data(), &[0xFF; 0x200]);
    }
}
