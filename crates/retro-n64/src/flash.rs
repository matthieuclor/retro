pub const FLASH_BYTES: usize = 0x2_0000;

const PAGE: usize = 128;
const SECTOR: usize = 0x4000;
const ERASED: u8 = 0xFF;
const SILICON_ID: [u8; 8] = [0x11, 0x11, 0x80, 0x01, 0x00, 0xC2, 0x00, 0x1D];
const READY: u8 = 0x80;
const ERASE_OK: u8 = 0x08;
const PROGRAM_OK: u8 = 0x04;

const CHIP_ERASE: u8 = 0x3C;
const SECTOR_ERASE: u8 = 0x4B;
const ERASE: u8 = 0x78;
const PROGRAM: u8 = 0xA5;
const LOAD_PAGE: u8 = 0xB4;
const STATUS: u8 = 0xD2;
const IDENTIFY: u8 = 0xE1;
const READ_ARRAY: u8 = 0xF0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    ReadArray,
    Status,
    Identify,
    LoadPage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Erase {
    Chip,
    Sector(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flash {
    mode: Mode,
    status: u8,
    erase: Option<Erase>,
    buffer: [u8; PAGE],
}

impl Default for Flash {
    fn default() -> Self {
        Self {
            mode: Mode::ReadArray,
            status: 0,
            erase: None,
            buffer: [ERASED; PAGE],
        }
    }
}

impl Flash {
    pub fn read(&self, data: &[u8], offset: usize) -> u8 {
        match self.mode {
            Mode::Status if offset & 1 == 1 => self.status,
            Mode::Status => 0,
            Mode::Identify => SILICON_ID[offset & 7],
            Mode::ReadArray | Mode::LoadPage => data.get(offset).copied().unwrap_or(0),
        }
    }

    pub fn write(&mut self, offset: usize, byte: u8) {
        match self.mode {
            Mode::LoadPage => self.buffer[offset % PAGE] = byte,
            Mode::Status => self.status = 0,
            Mode::ReadArray | Mode::Identify => {}
        }
    }

    pub fn command(&mut self, data: &mut [u8], value: u32) {
        let page = (value & 0xFFFF) as usize * PAGE;
        match (value >> 24) as u8 {
            CHIP_ERASE => self.erase = Some(Erase::Chip),
            SECTOR_ERASE => self.erase = Some(Erase::Sector(page & !(SECTOR - 1))),
            ERASE => {
                let range = match self.erase.take() {
                    Some(Erase::Chip) => 0..data.len(),
                    Some(Erase::Sector(start)) => start..(start + SECTOR).min(data.len()),
                    None => return,
                };
                if let Some(target) = data.get_mut(range) {
                    target.fill(ERASED);
                }
                self.status = READY | ERASE_OK;
                self.mode = Mode::Status;
            }
            PROGRAM => {
                if let Some(target) = data.get_mut(page..page + PAGE) {
                    target.copy_from_slice(&self.buffer);
                }
                self.status = READY | PROGRAM_OK;
                self.mode = Mode::Status;
            }
            LOAD_PAGE => {
                self.buffer = [ERASED; PAGE];
                self.mode = Mode::LoadPage;
            }
            STATUS => self.mode = Mode::Status,
            IDENTIFY => self.mode = Mode::Identify,
            READ_ARRAY => self.mode = Mode::ReadArray,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flash() -> (Flash, Vec<u8>) {
        (Flash::default(), vec![ERASED; FLASH_BYTES])
    }

    #[test]
    fn starts_in_read_array_mode() {
        let (flash, mut data) = flash();
        data[0x1_FFFF] = 0x42;

        assert_eq!(flash.read(&data, 0x1_FFFF), 0x42);
        assert_eq!(flash.read(&data, FLASH_BYTES), 0);
    }

    #[test]
    fn reports_the_silicon_id() {
        let (mut flash, mut data) = flash();

        flash.command(&mut data, 0xE100_0000);

        let id: Vec<u8> = (0..8).map(|offset| flash.read(&data, offset + 8)).collect();
        assert_eq!(id, SILICON_ID);
    }

    #[test]
    fn programs_a_page_loaded_through_the_buffer() {
        let (mut flash, mut data) = flash();

        flash.command(&mut data, 0xB400_0000);
        for offset in 0..4 {
            flash.write(offset, offset as u8 + 1);
        }
        assert_eq!(flash.read(&data, 0x80), ERASED);
        flash.command(&mut data, 0xA500_0001);

        assert_eq!(&data[0x80..0x86], &[1, 2, 3, 4, ERASED, ERASED]);
        assert_eq!(flash.mode, Mode::Status);
        assert_eq!(flash.read(&data, 0x83), READY | PROGRAM_OK);

        flash.command(&mut data, 0xA500_FFFF);
        assert_eq!(data.len(), FLASH_BYTES);
    }

    #[test]
    fn erases_a_sector_then_reports_the_status() {
        let (mut flash, mut data) = flash();
        data.fill(0);

        flash.command(&mut data, 0x4B00_0085);
        flash.command(&mut data, 0x7800_0000);

        assert!(data[0x4000..0x8000].iter().all(|&byte| byte == ERASED));
        assert_eq!(data[0x3FFF], 0);
        assert_eq!(data[0x8000], 0);
        assert_eq!(flash.read(&data, 0), 0);
        assert_eq!(flash.read(&data, 1), READY | ERASE_OK);

        flash.write(0, 0);
        assert_eq!(flash.read(&data, 3), 0);
    }

    #[test]
    fn erases_the_whole_chip_only_after_a_setup() {
        let (mut flash, mut data) = flash();
        data.fill(0);

        flash.command(&mut data, 0x7800_0000);
        assert!(data.iter().all(|&byte| byte == 0));
        assert_eq!(flash.mode, Mode::ReadArray);

        flash.command(&mut data, 0x3C00_0000);
        flash.command(&mut data, 0x7800_0000);
        assert!(data.iter().all(|&byte| byte == ERASED));

        flash.command(&mut data, 0x4B00_FFFF);
        flash.command(&mut data, 0x7800_0000);
        assert_eq!(data.len(), FLASH_BYTES);
    }

    #[test]
    fn switches_modes_and_ignores_unknown_commands() {
        let (mut flash, mut data) = flash();
        data[5] = 0x55;

        flash.command(&mut data, 0xD200_0000);
        assert_eq!(flash.mode, Mode::Status);
        flash.command(&mut data, 0x1200_0000);
        assert_eq!(flash.mode, Mode::Status);
        flash.command(&mut data, 0xF000_0000);
        flash.write(5, 0);

        assert_eq!(flash.read(&data, 5), 0x55);
        assert_eq!(flash, Flash::default());
    }
}
