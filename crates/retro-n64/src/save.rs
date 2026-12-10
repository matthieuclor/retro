const BLOCK: usize = 8;
const BLANK: u8 = 0xFF;
const INFO: u8 = 0x00;
const RESET_INFO: u8 = 0xFF;
const READ: u8 = 0x04;
const WRITE: u8 = 0x05;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveType {
    Eeprom4K,
    Eeprom16K,
}

impl SaveType {
    pub fn bytes(self) -> usize {
        match self {
            Self::Eeprom4K => 0x200,
            Self::Eeprom16K => 0x800,
        }
    }

    fn identifier(self) -> u8 {
        match self {
            Self::Eeprom4K => 0x80,
            Self::Eeprom16K => 0xC0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Save {
    kind: SaveType,
    data: Vec<u8>,
}

impl Save {
    pub fn new(kind: SaveType) -> Self {
        Self {
            kind,
            data: vec![BLANK; kind.bytes()],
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
        match *request {
            [INFO | RESET_INFO, ..] => Some(vec![0x00, self.kind.identifier(), 0x00]),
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
}
