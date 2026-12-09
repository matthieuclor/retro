mod boot;
mod map;

pub use map::Interface;

use map::{Target, decode};

use crate::Rom;

const RSP_MEMORY_SIZE: usize = 0x1000;
const PIF_RAM_SIZE: usize = 0x40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RamSize {
    Base,
    Expanded,
}

impl RamSize {
    pub fn bytes(self) -> usize {
        match self {
            Self::Base => 0x40_0000,
            Self::Expanded => 0x80_0000,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Registers {
    sp: [u32; 16],
    dp: [u32; 8],
    mi: [u32; 4],
    vi: [u32; 16],
    ai: [u32; 8],
    pi: [u32; 16],
    ri: [u32; 8],
    si: [u32; 16],
}

impl Registers {
    fn of(&self, interface: Interface) -> &[u32] {
        match interface {
            Interface::Sp => &self.sp,
            Interface::Dp => &self.dp,
            Interface::Mi => &self.mi,
            Interface::Vi => &self.vi,
            Interface::Ai => &self.ai,
            Interface::Pi => &self.pi,
            Interface::Ri => &self.ri,
            Interface::Si => &self.si,
        }
    }

    fn of_mut(&mut self, interface: Interface) -> &mut [u32] {
        match interface {
            Interface::Sp => &mut self.sp,
            Interface::Dp => &mut self.dp,
            Interface::Mi => &mut self.mi,
            Interface::Vi => &mut self.vi,
            Interface::Ai => &mut self.ai,
            Interface::Pi => &mut self.pi,
            Interface::Ri => &mut self.ri,
            Interface::Si => &mut self.si,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bus {
    rdram: Vec<u8>,
    dmem: Vec<u8>,
    imem: Vec<u8>,
    pif_ram: [u8; PIF_RAM_SIZE],
    cartridge: Vec<u8>,
    registers: Registers,
}

impl Bus {
    pub fn new(rom: &Rom, ram: RamSize) -> Self {
        Self {
            rdram: vec![0; ram.bytes()],
            dmem: vec![0; RSP_MEMORY_SIZE],
            imem: vec![0; RSP_MEMORY_SIZE],
            pif_ram: [0; PIF_RAM_SIZE],
            cartridge: rom.data().to_vec(),
            registers: Registers::default(),
        }
    }

    pub fn read_u8(&self, address: u32) -> u8 {
        u8::from_be_bytes(self.read(address))
    }

    pub fn read_u16(&self, address: u32) -> u16 {
        u16::from_be_bytes(self.read(address))
    }

    pub fn read_u32(&self, address: u32) -> u32 {
        u32::from_be_bytes(self.read(address))
    }

    pub fn read_u64(&self, address: u32) -> u64 {
        u64::from_be_bytes(self.read(address))
    }

    pub fn write_u8(&mut self, address: u32, value: u8) {
        self.write(address, value.to_be_bytes());
    }

    pub fn write_u16(&mut self, address: u32, value: u16) {
        self.write(address, value.to_be_bytes());
    }

    pub fn write_u32(&mut self, address: u32, value: u32) {
        self.write(address, value.to_be_bytes());
    }

    pub fn write_u64(&mut self, address: u32, value: u64) {
        self.write(address, value.to_be_bytes());
    }

    pub fn register(&self, interface: Interface, index: usize) -> u32 {
        self.registers.of(interface)[index]
    }

    fn read<const N: usize>(&self, address: u32) -> [u8; N] {
        match decode(address) {
            Target::Rdram(offset) => copy(&self.rdram, offset),
            Target::Dmem(offset) => copy(&self.dmem, offset),
            Target::Imem(offset) => copy(&self.imem, offset),
            Target::CartridgeRom(offset) => copy(&self.cartridge, offset),
            Target::PifRam(offset) => copy(&self.pif_ram, offset),
            Target::Register(interface, index) if N <= 4 => {
                let word = self.registers.of(interface)[index].to_be_bytes();
                copy(&word, address as usize % 4)
            }
            Target::Register(..) | Target::RdramRegisters | Target::Unmapped => [0; N],
        }
    }

    fn write<const N: usize>(&mut self, address: u32, bytes: [u8; N]) {
        match decode(address) {
            Target::Rdram(offset) => paste(&mut self.rdram, offset, &bytes),
            Target::Dmem(offset) => paste(&mut self.dmem, offset, &bytes),
            Target::Imem(offset) => paste(&mut self.imem, offset, &bytes),
            Target::PifRam(offset) => paste(&mut self.pif_ram, offset, &bytes),
            Target::Register(interface, index) => {
                let mut word = [0; 4];
                paste(&mut word, address as usize % 4, &bytes[..N.min(4)]);
                self.registers.of_mut(interface)[index] = u32::from_be_bytes(word);
            }
            Target::CartridgeRom(_) | Target::RdramRegisters | Target::Unmapped => {}
        }
    }
}

fn copy<const N: usize>(memory: &[u8], offset: usize) -> [u8; N] {
    let mut bytes = [0; N];
    if let Some(source) = memory.get(offset..offset + N) {
        bytes.copy_from_slice(source);
    }
    bytes
}

fn paste(memory: &mut [u8], offset: usize, bytes: &[u8]) {
    if let Some(target) = memory.get_mut(offset..offset + bytes.len()) {
        target.copy_from_slice(bytes);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn test_rom() -> Rom {
        let mut bytes = vec![0; 0x20_0000];
        bytes[..4].copy_from_slice(&[0x80, 0x37, 0x12, 0x40]);
        bytes[0x08..0x0C].copy_from_slice(&0x8000_0400_u32.to_be_bytes());
        for (index, byte) in bytes.iter_mut().enumerate().skip(0x40) {
            *byte = (index % 251) as u8;
        }
        Rom::parse(&bytes).unwrap()
    }

    fn bus() -> Bus {
        Bus::new(&test_rom(), RamSize::Expanded)
    }

    #[test]
    fn sizes_rdram_with_or_without_the_expansion_pak() {
        assert_eq!(RamSize::Base.bytes(), 4 * 1024 * 1024);
        assert_eq!(RamSize::Expanded.bytes(), 8 * 1024 * 1024);
        assert_eq!(Bus::new(&test_rom(), RamSize::Base).rdram.len(), 0x40_0000);
    }

    #[test]
    fn reads_and_writes_memory_in_big_endian() {
        let mut bus = bus();

        bus.write_u64(0x0010_0000, 0x0102_0304_0506_0708);

        assert_eq!(bus.read_u8(0x0010_0000), 0x01);
        assert_eq!(bus.read_u16(0x0010_0002), 0x0304);
        assert_eq!(bus.read_u32(0x0010_0004), 0x0506_0708);
        assert_eq!(bus.read_u64(0x0010_0000), 0x0102_0304_0506_0708);

        bus.write_u8(0x0010_0001, 0xFF);
        bus.write_u16(0x0010_0006, 0xAABB);

        assert_eq!(bus.read_u64(0x0010_0000), 0x01FF_0304_0506_AABB);
    }

    #[test]
    fn reaches_every_memory_through_its_mirrors() {
        let mut bus = bus();

        bus.write_u32(0x0400_0010, 0x1111_1111);
        bus.write_u32(0x0400_1010, 0x2222_2222);
        bus.write_u32(0x1FC0_07C0, 0x3333_3333);

        assert_eq!(bus.read_u32(0x0400_2010), 0x1111_1111);
        assert_eq!(bus.read_u32(0x0403_F010), 0x2222_2222);
        assert_eq!(bus.read_u32(0x1FC0_07C0), 0x3333_3333);
    }

    #[test]
    fn reads_the_cartridge_but_ignores_writes() {
        let mut bus = bus();
        let original = bus.read_u32(0x1000_1000);

        bus.write_u32(0x1000_1000, 0xDEAD_BEEF);

        assert_eq!(bus.read_u32(0x1000_0000), 0x8037_1240);
        assert_eq!(bus.read_u32(0x1000_1000), original);
        assert_eq!(bus.read_u32(0x1100_0000), 0);
    }

    #[test]
    fn accesses_registers_as_whole_words() {
        let mut bus = bus();

        bus.write_u32(0x0430_000C, 0x0000_00AA);
        bus.write_u8(0x0440_0002, 0x12);
        bus.write_u16(0x0450_0006, 0x3456);
        bus.write_u64(0x0460_0000, 0x1122_3344_5566_7788);

        assert_eq!(bus.register(Interface::Mi, 3), 0x0000_00AA);
        assert_eq!(bus.read_u32(0x0430_001C), 0x0000_00AA);
        assert_eq!(bus.read_u8(0x0430_000F), 0xAA);
        assert_eq!(bus.register(Interface::Vi, 0), 0x0000_1200);
        assert_eq!(bus.register(Interface::Ai, 1), 0x0000_3456);
        assert_eq!(bus.register(Interface::Pi, 0), 0x1122_3344);
        assert_eq!(bus.read_u64(0x0430_000C), 0);
    }

    #[test]
    fn keeps_each_interface_apart() {
        let mut bus = bus();

        for (index, address) in [
            0x0404_0000,
            0x0410_0000,
            0x0430_0000,
            0x0440_0000,
            0x0450_0000,
            0x0460_0000,
            0x0470_0000,
            0x0480_0000,
        ]
        .into_iter()
        .enumerate()
        {
            bus.write_u32(address, index as u32 + 1);
        }

        assert_eq!(
            [
                Interface::Sp,
                Interface::Dp,
                Interface::Mi,
                Interface::Vi,
                Interface::Ai,
                Interface::Pi,
                Interface::Ri,
                Interface::Si,
            ]
            .map(|interface| bus.register(interface, 0)),
            [1, 2, 3, 4, 5, 6, 7, 8]
        );
    }

    #[test]
    fn ignores_unmapped_areas_and_rdram_registers() {
        let mut bus = bus();

        for address in [0x03F0_0000, 0x0490_0000, 0x0090_0000] {
            bus.write_u32(address, 0x1234_5678);

            assert_eq!(bus.read_u32(address), 0, "{address:#010X}");
        }
        assert_eq!(bus, Bus::new(&test_rom(), RamSize::Expanded));
    }
}
