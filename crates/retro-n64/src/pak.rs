pub const PAK_BYTES: usize = 0x8000;

const BLOCK: usize = 32;
const POLYNOMIAL: u8 = 0x85;
const ADDRESS_TABLE: [u8; 11] = [
    0x01, 0x1A, 0x0D, 0x1C, 0x0E, 0x07, 0x19, 0x16, 0x0B, 0x1F, 0x15,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControllerPak {
    data: Vec<u8>,
}

impl Default for ControllerPak {
    fn default() -> Self {
        Self {
            data: vec![0; PAK_BYTES],
        }
    }
}

impl ControllerPak {
    pub fn with_data(bytes: &[u8]) -> Self {
        let mut pak = Self::default();
        let count = bytes.len().min(PAK_BYTES);
        pak.data[..count].copy_from_slice(&bytes[..count]);
        pak
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub(crate) fn read(&self, address: usize) -> [u8; BLOCK] {
        let mut block = [0; BLOCK];
        if let Some(source) = self.data.get(address..address + BLOCK) {
            block.copy_from_slice(source);
        }
        block
    }

    pub(crate) fn write(&mut self, address: usize, block: &[u8]) {
        if let Some(target) = self.data.get_mut(address..address + BLOCK) {
            target.copy_from_slice(block);
        }
    }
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
