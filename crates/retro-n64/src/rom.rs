mod saves;

use crate::SaveType;
use std::fmt;

const HEADER_SIZE: usize = 0x40;
const BOOT_CODE_END: usize = 0x1000;
const TITLE: std::ops::Range<usize> = 0x20..0x34;
const BIG_ENDIAN: [u8; 4] = [0x80, 0x37, 0x12, 0x40];
const BYTE_SWAPPED: [u8; 4] = [0x37, 0x80, 0x40, 0x12];
const LITTLE_ENDIAN: [u8; 4] = [0x40, 0x12, 0x37, 0x80];
const HALFWIDTH_KATAKANA: u32 = 0xFF61;
const REPLACEMENT: char = '\u{FFFD}';
const HOMEBREW: [u8; 2] = *b"ED";

const X103_BOOT_CODE: u32 = 0x0B05_0EE0;
const X105_BOOT_CODE: u32 = 0x98BC_2C86;
const X106_BOOT_CODE: u32 = 0xACC8_580A;
const X102_SEED: u8 = 0x3F;
const X103_SEED: u8 = 0x78;
const X105_SEED: u8 = 0x91;
const X106_SEED: u8 = 0x85;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteOrder {
    BigEndian,
    ByteSwapped,
    LittleEndian,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoStandard {
    Ntsc,
    Pal,
    Mpal,
}

impl VideoStandard {
    pub fn tv_type(self) -> u32 {
        match self {
            Self::Pal => 0,
            Self::Ntsc => 1,
            Self::Mpal => 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RomError {
    TooSmall(usize),
    UnknownByteOrder([u8; 4]),
    Misaligned(usize),
}

impl fmt::Display for RomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooSmall(size) => write!(f, "ROM of {size} bytes is smaller than its boot code"),
            Self::UnknownByteOrder(bytes) => write!(f, "unknown ROM byte order {bytes:02X?}"),
            Self::Misaligned(size) => {
                write!(f, "ROM of {size} bytes does not match its byte order")
            }
        }
    }
}

impl std::error::Error for RomError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub pi_config: u32,
    pub clock_rate: u32,
    pub boot_address: u32,
    pub libultra_version: u32,
    pub check_code: u64,
    pub title: String,
    pub category: u8,
    pub unique_code: [u8; 2],
    pub destination: u8,
    pub version: u8,
}

impl Header {
    fn read(data: &[u8]) -> Self {
        Self {
            pi_config: word(data, 0x00),
            clock_rate: word(data, 0x04),
            boot_address: word(data, 0x08),
            libultra_version: word(data, 0x0C),
            check_code: (u64::from(word(data, 0x10)) << 32) | u64::from(word(data, 0x14)),
            title: decode_title(&data[TITLE]),
            category: data[0x3B],
            unique_code: [data[0x3C], data[0x3D]],
            destination: data[0x3E],
            version: data[0x3F],
        }
    }

    pub fn save_type(&self) -> Option<SaveType> {
        if self.unique_code != HOMEBREW {
            return saves::save_type(self);
        }
        match self.version >> 4 {
            1 => Some(SaveType::Eeprom4K),
            2 => Some(SaveType::Eeprom16K),
            3 => Some(SaveType::Sram32K),
            4 => Some(SaveType::Sram96K),
            5 => Some(SaveType::Flash),
            6 => Some(SaveType::Sram128K),
            _ => None,
        }
    }

    pub fn game_code(&self) -> String {
        [
            self.category,
            self.unique_code[0],
            self.unique_code[1],
            self.destination,
        ]
        .into_iter()
        .map(char::from)
        .collect()
    }

    pub fn video_standard(&self) -> VideoStandard {
        match self.destination {
            b'D' | b'F' | b'H' | b'I' | b'L' | b'P' | b'S' | b'U' | b'W' | b'X' | b'Y' | b'Z' => {
                VideoStandard::Pal
            }
            b'B' => VideoStandard::Mpal,
            _ => VideoStandard::Ntsc,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rom {
    pub byte_order: ByteOrder,
    pub header: Header,
    data: Vec<u8>,
}

impl Rom {
    pub fn parse(bytes: &[u8]) -> Result<Self, RomError> {
        if bytes.len() < BOOT_CODE_END {
            return Err(RomError::TooSmall(bytes.len()));
        }
        let magic = [bytes[0], bytes[1], bytes[2], bytes[3]];
        let (byte_order, data) = match magic {
            BIG_ENDIAN => (ByteOrder::BigEndian, bytes.to_vec()),
            BYTE_SWAPPED => (ByteOrder::ByteSwapped, reorder::<2>(bytes)?),
            LITTLE_ENDIAN => (ByteOrder::LittleEndian, reorder::<4>(bytes)?),
            _ => return Err(RomError::UnknownByteOrder(magic)),
        };
        Ok(Self {
            byte_order,
            header: Header::read(&data),
            data,
        })
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn boot_code(&self) -> &[u8] {
        &self.data[HEADER_SIZE..BOOT_CODE_END]
    }

    pub fn encrypted_boot_code(&self) -> bool {
        crc32(self.boot_code()) == X105_BOOT_CODE
    }

    pub fn cic_seed(&self) -> u8 {
        seed(crc32(self.boot_code()))
    }
}

fn seed(boot_code: u32) -> u8 {
    match boot_code {
        X103_BOOT_CODE => X103_SEED,
        X105_BOOT_CODE => X105_SEED,
        X106_BOOT_CODE => X106_SEED,
        _ => X102_SEED,
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

#[cfg(test)]
pub(crate) fn forge_x105_boot_code(bytes: &mut [u8]) {
    let last = BOOT_CODE_END - 4;
    let state = !crc32(&bytes[HEADER_SIZE..last]);
    let goal = (0..32).fold(!X105_BOOT_CODE, |crc, _| {
        if crc & 0x8000_0000 != 0 {
            ((crc ^ 0xEDB8_8320) << 1) | 1
        } else {
            crc << 1
        }
    });
    bytes[last..BOOT_CODE_END].copy_from_slice(&(goal ^ state).to_le_bytes());
}

fn reorder<const WIDTH: usize>(bytes: &[u8]) -> Result<Vec<u8>, RomError> {
    let (chunks, rest) = bytes.as_chunks::<WIDTH>();
    if !rest.is_empty() {
        return Err(RomError::Misaligned(bytes.len()));
    }
    Ok(chunks
        .iter()
        .flat_map(|chunk| chunk.iter().rev().copied())
        .collect())
}

fn word(data: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn decode_title(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .rposition(|&byte| byte != b' ' && byte != 0)
        .map_or(0, |last| last + 1);
    bytes[..end]
        .iter()
        .map(|&byte| match byte {
            0x20..=0x7E => char::from(byte),
            0xA1..=0xDF => {
                char::from_u32(HALFWIDTH_KATAKANA + u32::from(byte - 0xA1)).unwrap_or(REPLACEMENT)
            }
            _ => REPLACEMENT,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn big_endian_rom(title: &[u8], destination: u8) -> Vec<u8> {
        let mut rom = vec![0; 0x2000];
        rom[..4].copy_from_slice(&BIG_ENDIAN);
        rom[0x04..0x08].copy_from_slice(&0x0000_000F_u32.to_be_bytes());
        rom[0x08..0x0C].copy_from_slice(&0x8000_0400_u32.to_be_bytes());
        rom[0x0C..0x10].copy_from_slice(&[0x00, 0x00, 0x14, b'L']);
        rom[0x10..0x18].copy_from_slice(&0x635A_2BFF_8B02_2326_u64.to_be_bytes());
        rom[TITLE].fill(b' ');
        rom[0x20..0x20 + title.len()].copy_from_slice(title);
        rom[0x3B..0x40].copy_from_slice(&[b'N', b'S', b'M', destination, 1]);
        rom[0x40] = 0xAB;
        rom
    }

    fn swapped<const WIDTH: usize>(rom: &[u8]) -> Vec<u8> {
        rom.as_chunks::<WIDTH>()
            .0
            .iter()
            .flat_map(|chunk| chunk.iter().rev().copied())
            .collect()
    }

    #[test]
    fn reads_the_header_of_a_big_endian_rom() {
        let rom = Rom::parse(&big_endian_rom(b"SUPER MARIO 64", b'E')).unwrap();

        assert_eq!(rom.byte_order, ByteOrder::BigEndian);
        assert_eq!(
            rom.header,
            Header {
                pi_config: 0x8037_1240,
                clock_rate: 0x0000_000F,
                boot_address: 0x8000_0400,
                libultra_version: 0x0000_144C,
                check_code: 0x635A_2BFF_8B02_2326,
                title: "SUPER MARIO 64".to_string(),
                category: b'N',
                unique_code: *b"SM",
                destination: b'E',
                version: 1,
            }
        );
        assert_eq!(rom.header.game_code(), "NSME");
        assert_eq!(rom.header.save_type(), Some(SaveType::Eeprom4K));
        assert_eq!(rom.boot_code().len(), 0xFC0);
        assert_eq!(rom.boot_code()[0], 0xAB);
    }

    #[test]
    fn reads_the_save_type_of_the_homebrew_header() {
        let mut bytes = big_endian_rom(b"HOMEBREW", b'E');
        bytes[0x3C..0x3E].copy_from_slice(b"ED");

        for (version, save) in [
            (0x10, Some(SaveType::Eeprom4K)),
            (0x21, Some(SaveType::Eeprom16K)),
            (0x30, Some(SaveType::Sram32K)),
            (0x40, Some(SaveType::Sram96K)),
            (0x50, Some(SaveType::Flash)),
            (0x60, Some(SaveType::Sram128K)),
            (0x00, None),
            (0x70, None),
        ] {
            bytes[0x3F] = version;
            let rom = Rom::parse(&bytes).unwrap();

            assert_eq!(rom.header.save_type(), save, "{version:#04X}");
        }
    }

    #[test]
    fn normalizes_every_byte_order_to_big_endian() {
        let original = big_endian_rom(b"ZELDA", b'P');

        for (bytes, order) in [
            (swapped::<2>(&original), ByteOrder::ByteSwapped),
            (swapped::<4>(&original), ByteOrder::LittleEndian),
        ] {
            let rom = Rom::parse(&bytes).unwrap();

            assert_eq!(rom.byte_order, order);
            assert_eq!(rom.data(), original.as_slice());
            assert_eq!(rom.header.title, "ZELDA");
        }
    }

    #[test]
    fn decodes_ascii_and_halfwidth_katakana_titles() {
        assert_eq!(decode_title(b"MARIO\0\0  "), "MARIO");
        assert_eq!(
            decode_title(&[0xCF, 0xD8, 0xB5, b' ', b'6', b'4']),
            "ﾏﾘｵ 64"
        );
        assert_eq!(decode_title(&[b'A', 0x01, 0xFF]), "A\u{FFFD}\u{FFFD}");
        assert_eq!(decode_title(b"    "), "");
    }

    #[test]
    fn derives_the_video_standard_from_the_destination() {
        for (destination, standard) in [
            (b'E', VideoStandard::Ntsc),
            (b'J', VideoStandard::Ntsc),
            (0, VideoStandard::Ntsc),
            (b'P', VideoStandard::Pal),
            (b'D', VideoStandard::Pal),
            (b'U', VideoStandard::Pal),
            (b'B', VideoStandard::Mpal),
        ] {
            let rom = Rom::parse(&big_endian_rom(b"GAME", destination)).unwrap();

            assert_eq!(rom.header.video_standard(), standard, "{destination}");
        }
    }

    #[test]
    fn numbers_the_video_standard_like_the_ipl3() {
        assert_eq!(
            [VideoStandard::Pal, VideoStandard::Ntsc, VideoStandard::Mpal]
                .map(VideoStandard::tv_type),
            [0, 1, 2]
        );
    }

    #[test]
    fn checksums_the_boot_code_with_crc32() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn recognizes_the_encrypted_boot_code_of_the_x105() {
        let mut bytes = big_endian_rom(b"GAME", b'E');
        let plain = Rom::parse(&bytes).unwrap();
        forge_x105_boot_code(&mut bytes);
        let encrypted = Rom::parse(&bytes).unwrap();

        assert!(!plain.encrypted_boot_code());
        assert!(encrypted.encrypted_boot_code());
        assert_eq!(encrypted.cic_seed(), 0x91);
    }

    #[test]
    fn picks_the_seed_of_the_cic_matching_the_boot_code() {
        assert_eq!(
            [
                0x6170_A4A1,
                0x90BB_6CB5,
                0x0B05_0EE0,
                0x98BC_2C86,
                0xACC8_580A,
                0
            ]
            .map(seed),
            [0x3F, 0x3F, 0x78, 0x91, 0x85, 0x3F]
        );
        assert_eq!(
            Rom::parse(&big_endian_rom(b"GAME", b'E'))
                .unwrap()
                .cic_seed(),
            0x3F
        );
    }

    #[test]
    fn rejects_invalid_roms() {
        let mut unknown = big_endian_rom(b"GAME", b'E');
        unknown[..4].copy_from_slice(&[1, 2, 3, 4]);
        let mut odd = swapped::<2>(&big_endian_rom(b"GAME", b'E'));
        odd.push(0);
        let mut unaligned = swapped::<4>(&big_endian_rom(b"GAME", b'E'));
        unaligned.extend([0, 0]);

        for (bytes, error, message) in [
            (
                vec![0; 0xFFF],
                RomError::TooSmall(0xFFF),
                "ROM of 4095 bytes is smaller than its boot code",
            ),
            (
                unknown,
                RomError::UnknownByteOrder([1, 2, 3, 4]),
                "unknown ROM byte order [01, 02, 03, 04]",
            ),
            (
                odd,
                RomError::Misaligned(0x2001),
                "ROM of 8193 bytes does not match its byte order",
            ),
            (
                unaligned,
                RomError::Misaligned(0x2002),
                "ROM of 8194 bytes does not match its byte order",
            ),
        ] {
            let parsed = Rom::parse(&bytes).unwrap_err();

            assert_eq!(parsed, error);
            assert_eq!(parsed.to_string(), message);
        }
    }
}
