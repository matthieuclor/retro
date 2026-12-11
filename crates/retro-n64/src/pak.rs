pub const PAK_BYTES: usize = 0x8000;

const BLOCK: usize = 32;
const PAGE: usize = 256;
const PAGES: usize = PAK_BYTES / PAGE;
const ID_BLOCKS: [usize; 4] = [0x20, 0x60, 0x80, 0xC0];
const DEVICE_ID: usize = 0x19;
const BANK_SIZE: usize = 0x1A;
const ID_CHECKSUM: usize = 0x1C;
const ID_CHECKSUM_BASE: u16 = 0xFFF2;
const INODE_PAGES: [usize; 2] = [1, 2];
const INODE_CHECKSUM: usize = 1;
const FIRST_FILE_PAGE: usize = 5;
const FREE_PAGE: u8 = 0x03;
const POLYNOMIAL: u8 = 0x85;
const RUMBLE_PROBE: std::ops::Range<usize> = 0x8000..0x9000;
const RUMBLE_MOTOR: std::ops::Range<usize> = 0xC000..0xD000;
const RUMBLE_PRESENT: u8 = 0x80;
const ADDRESS_TABLE: [u8; 11] = [
    0x01, 0x1A, 0x0D, 0x1C, 0x0E, 0x07, 0x19, 0x16, 0x0B, 0x1F, 0x15,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControllerPak {
    data: Vec<u8>,
}

impl Default for ControllerPak {
    fn default() -> Self {
        let mut data = vec![0; PAK_BYTES];
        let id = id_block();
        for offset in ID_BLOCKS {
            data[offset..offset + BLOCK].copy_from_slice(&id);
        }
        for page in INODE_PAGES {
            let inodes = &mut data[page * PAGE..(page + 1) * PAGE];
            for entry in FIRST_FILE_PAGE..PAGES {
                inodes[entry * 2 + 1] = FREE_PAGE;
            }
            inodes[INODE_CHECKSUM] = inodes[FIRST_FILE_PAGE * 2..]
                .iter()
                .fold(0, |sum: u8, &byte| sum.wrapping_add(byte));
        }
        Self { data }
    }
}

impl ControllerPak {
    pub fn with_data(bytes: &[u8]) -> Self {
        let mut data = vec![0; PAK_BYTES];
        let count = bytes.len().min(PAK_BYTES);
        data[..count].copy_from_slice(&bytes[..count]);
        Self { data }
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    fn read(&self, address: usize) -> [u8; BLOCK] {
        let mut block = [0; BLOCK];
        if let Some(source) = self.data.get(address..address + BLOCK) {
            block.copy_from_slice(source);
        }
        block
    }

    fn write(&mut self, address: usize, block: &[u8]) {
        if let Some(target) = self.data.get_mut(address..address + BLOCK) {
            target.copy_from_slice(block);
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RumblePak {
    motor: bool,
}

impl RumblePak {
    pub fn rumbling(&self) -> bool {
        self.motor
    }

    fn read(&self, address: usize) -> [u8; BLOCK] {
        if RUMBLE_PROBE.contains(&address) {
            [RUMBLE_PRESENT; BLOCK]
        } else {
            [0; BLOCK]
        }
    }

    fn write(&mut self, address: usize, block: &[u8]) {
        if RUMBLE_MOTOR.contains(&address) {
            self.motor = block[BLOCK - 1] != 0;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Accessory {
    ControllerPak(ControllerPak),
    RumblePak(RumblePak),
}

impl Accessory {
    pub fn controller_pak(&self) -> Option<&ControllerPak> {
        match self {
            Self::ControllerPak(pak) => Some(pak),
            Self::RumblePak(_) => None,
        }
    }

    pub fn rumbling(&self) -> bool {
        match self {
            Self::ControllerPak(_) => false,
            Self::RumblePak(pak) => pak.rumbling(),
        }
    }

    pub(crate) fn read(&self, address: usize) -> [u8; BLOCK] {
        match self {
            Self::ControllerPak(pak) => pak.read(address),
            Self::RumblePak(pak) => pak.read(address),
        }
    }

    pub(crate) fn write(&mut self, address: usize, block: &[u8]) {
        match self {
            Self::ControllerPak(pak) => pak.write(address, block),
            Self::RumblePak(pak) => pak.write(address, block),
        }
    }
}

fn id_block() -> [u8; BLOCK] {
    let mut id = [0; BLOCK];
    id[DEVICE_ID] = 1;
    id[BANK_SIZE] = 1;
    let sum = id[..ID_CHECKSUM]
        .as_chunks::<2>()
        .0
        .iter()
        .fold(0, |sum: u16, &word| {
            sum.wrapping_add(u16::from_be_bytes(word))
        });
    id[ID_CHECKSUM..ID_CHECKSUM + 2].copy_from_slice(&sum.to_be_bytes());
    id[ID_CHECKSUM + 2..].copy_from_slice(&ID_CHECKSUM_BASE.wrapping_sub(sum).to_be_bytes());
    id
}

pub(crate) fn address(high: u8, low: u8) -> Option<usize> {
    let raw = u16::from_be_bytes([high, low]);
    let checksum = ADDRESS_TABLE
        .iter()
        .enumerate()
        .filter(|(index, _)| raw & (0x8000 >> index) != 0)
        .fold(0, |sum, (_, value)| sum ^ value);
    (checksum == low & 0x1F).then_some(usize::from(raw & !0x1F))
}

pub(crate) fn crc(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |crc, byte| {
        (0..8).fold(crc ^ byte, |crc, _| {
            if crc & 0x80 != 0 {
                (crc << 1) ^ POLYNOMIAL
            } else {
                crc << 1
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comes_formatted_like_a_blank_pak() {
        let pak = ControllerPak::default();
        let data = pak.data();
        let mut id = [0; 32];
        id[0x19..].copy_from_slice(&[0x01, 0x01, 0x00, 0x01, 0x01, 0xFE, 0xF1]);
        let mut inodes = [0; 256];
        inodes[1] = 0x71;
        for entry in 5..128 {
            inodes[entry * 2 + 1] = 0x03;
        }

        for offset in [0x20, 0x60, 0x80, 0xC0] {
            assert_eq!(data[offset..offset + 32], id, "{offset:#X}");
        }
        assert!(data[..0x20].iter().all(|&byte| byte == 0));
        assert_eq!(data[0x100..0x200], inodes);
        assert_eq!(data[0x200..0x300], inodes);
        assert!(data[0x300..].iter().all(|&byte| byte == 0));
    }

    #[test]
    fn answers_the_probe_and_drives_the_motor_like_a_rumble_pak() {
        let mut pak = Accessory::RumblePak(RumblePak::default());

        assert_eq!(pak.read(0x8000), [0x80; BLOCK]);
        assert_eq!(pak.read(0x8FE0), [0x80; BLOCK]);
        assert_eq!(pak.read(0x9000), [0; BLOCK]);
        assert_eq!(pak.controller_pak(), None);

        pak.write(0x8000, &[0xFE; BLOCK]);
        assert_eq!(pak.read(0x8000), [0x80; BLOCK]);
        assert!(!pak.rumbling());

        pak.write(0xC000, &[0x01; BLOCK]);
        assert!(pak.rumbling());
        pak.write(0xD000, &[0x00; BLOCK]);
        assert!(pak.rumbling());
        pak.write(0xCFE0, &[0x00; BLOCK]);
        assert!(!pak.rumbling());
    }

    #[test]
    fn keeps_a_controller_pak_still_and_readable() {
        let mut pak = Accessory::ControllerPak(ControllerPak::with_data(&[0x07; 4]));

        pak.write(0x20, &[0x09; BLOCK]);

        assert!(!pak.rumbling());
        assert_eq!(pak.read(0)[..5], [0x07, 0x07, 0x07, 0x07, 0]);
        assert_eq!(pak.controller_pak().unwrap().data()[0x20], 0x09);
    }

    #[test]
    fn computes_the_data_crc() {
        assert_eq!(crc(&[0x00; BLOCK]), 0x00);
        assert_eq!(crc(&[0x80; BLOCK]), 0xB8);
        assert_eq!(crc(&[0x01; BLOCK]), 0xEB);
    }

    #[test]
    fn checks_the_address_checksum() {
        assert_eq!(address(0x00, 0x00), Some(0));
        assert_eq!(address(0x80, 0x01), Some(0x8000));
        assert_eq!(address(0x00, 0x35), Some(0x20));
        assert_eq!(address(0x01, 0x15), None);
        assert_eq!(address(0xC0, 0x1B), Some(0xC000));
    }

    #[test]
    fn reads_and_writes_32_byte_blocks() {
        let mut pak = ControllerPak::with_data(&[7; 0x9000]);
        assert_eq!(pak.data().len(), PAK_BYTES);

        pak.write(0x7FE0, &[1; BLOCK]);

        assert_eq!(pak.read(0x7FE0), [1; BLOCK]);
        assert_eq!(pak.read(0x7FC0), [7; BLOCK]);
        assert_eq!(pak.read(0x8000), [0; BLOCK]);
        pak.write(0x8000, &[2; BLOCK]);
        assert_eq!(pak, {
            let mut expected = ControllerPak::with_data(&[7; PAK_BYTES]);
            expected.write(0x7FE0, &[1; BLOCK]);
            expected
        });
    }
}
