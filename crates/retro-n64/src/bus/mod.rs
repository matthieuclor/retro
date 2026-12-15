mod ai;
mod boot;
mod dp;
mod map;
mod mi;
mod pi;
mod pif;
mod port;
mod si;
mod sp;
mod vi;

use std::{cell::Cell, collections::VecDeque};

const DEPTH: usize = 2;

pub use map::Interface;

pub(crate) fn frame_of(registers: [u32; 16], rdram: &Rdram) -> Option<Frame> {
    Vi::with_registers(registers).frame(rdram)
}

pub(crate) fn scan_of(registers: [u32; 16]) -> Option<vi::Scan> {
    Vi::with_registers(registers).scan()
}

use ai::Ai;
use dp::Dp;
use map::{Target, decode};
use mi::Mi;
use pi::Pi;
use pif::Pif;
use si::Si;
use sp::Sp;
use vi::{Scan, Vi};

use crate::{
    Accessory, Controller, Frame, Rdp, Rom, Save,
    dmem::Dmem,
    rdp::Footprint,
    rdram::Rdram,
    replay::{Capture, Recorder},
    stream::Stream,
};

const RSP_MEMORY_SIZE: usize = 0x1000;
pub(crate) const CODE_PAGE_SHIFT: u32 = 12;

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
    ri: [u32; 8],
}

pub struct Bus {
    rdram: Rdram,
    dmem: Dmem,
    imem: Box<[u8; RSP_MEMORY_SIZE]>,
    imem_written: u64,
    pif: Pif,
    save: Option<Save>,
    cartridge: Vec<u8>,
    registers: Registers,
    ai: Ai,
    mi: Mi,
    vi: Vi,
    pi: Pi,
    si: Si,
    sp: Sp,
    dp: Dp,
    rdp: Option<Box<Rdp>>,
    footprint: Footprint,
    pending_cycles: u64,
    elapsed: u64,
    next_event: u64,
    capture: VecDeque<(Scan, u64)>,
    shown: Option<Frame>,
    code: Vec<u8>,
    dirty: Vec<u32>,
    recorder: Option<Box<Recorder>>,
    stream: Option<Box<Stream>>,
}

impl Bus {
    pub fn new(rom: &Rom, ram: RamSize) -> Self {
        Self {
            rdram: Rdram::new(ram.bytes()),
            dmem: Dmem::default(),
            imem: Box::new([0; RSP_MEMORY_SIZE]),
            imem_written: 0,
            pif: Pif::default(),
            save: None,
            cartridge: rom.data().to_vec(),
            registers: Registers::default(),
            ai: Ai::default(),
            mi: Mi::default(),
            vi: Vi::default(),
            pi: Pi::default(),
            si: Si::default(),
            sp: Sp::default(),
            dp: Dp::default(),
            rdp: Some(Box::default()),
            footprint: Footprint::default(),
            pending_cycles: 0,
            elapsed: 0,
            next_event: 0,
            capture: VecDeque::new(),
            shown: None,
            code: vec![0; ram.bytes() >> CODE_PAGE_SHIFT],
            dirty: Vec::new(),
            recorder: None,
            stream: None,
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
        match interface {
            Interface::Mi => self.mi.read(index),
            Interface::Vi => self.vi.read(index),
            Interface::Pi => self.read_pi(index),
            Interface::Sp => self.read_sp(index),
            Interface::Dp => self.read_dp(index),
            Interface::Ai => self.read_ai(index),
            Interface::Ri => self.registers.ri[index],
            Interface::Si => self.read_si(index),
        }
    }

    pub fn frame(&self) -> Option<Frame> {
        self.vi.frame(&self.rdram)
    }

    pub fn start_recording(&mut self) -> bool {
        let Some(rdp) = &self.rdp else {
            return false;
        };
        self.recorder = Some(Box::new(Recorder::new(
            self.rdram.whole(),
            rdp.hidden(),
            rdp.state(),
        )));
        true
    }

    pub fn record_field(&mut self) {
        if let Some(recorder) = &mut self.recorder {
            let scan = self.vi.scan().map(|scan| scan.range());
            recorder.field(self.rdram.whole(), self.vi.registers(), scan);
        }
    }

    pub fn stop_recording(&mut self) -> Option<Capture> {
        self.recorder.take().map(|recorder| recorder.finish())
    }

    pub fn capture_frame(&mut self) {
        self.poll_frame();
        while let Some(entry) = (self.capture.len() >= DEPTH)
            .then(|| self.capture.pop_front())
            .flatten()
        {
            self.show(entry);
        }
        let scan = self.vi.scan();
        let ticket = scan
            .as_ref()
            .and_then(|scan| self.rdram.capture(scan.range()));
        match (scan, ticket) {
            (Some(scan), Some(ticket)) => self.capture.push_back((scan, ticket)),
            _ => {
                self.settle_frame();
                self.shown = self.frame();
            }
        }
    }

    pub fn shown_frame(&self) -> Option<&Frame> {
        self.shown.as_ref()
    }

    pub fn poll_frame(&mut self) {
        while let Some(entry) = self
            .capture
            .front()
            .is_some_and(|&(_, ticket)| self.rdram.ready(ticket))
            .then(|| self.capture.pop_front())
            .flatten()
        {
            self.show(entry);
        }
    }

    pub fn settle_frame(&mut self) {
        while let Some(entry) = self.capture.pop_front() {
            self.show(entry);
        }
    }

    fn show(&mut self, (scan, ticket): (Scan, u64)) {
        let bytes = self.rdram.captured(ticket);
        self.shown = Some(scan.render(&bytes, scan.range().start, self.rdram.len()));
    }

    pub fn fields(&self) -> u64 {
        self.vi.fields()
    }

    pub fn field_rate(&self) -> f64 {
        self.vi.field_rate()
    }

    pub fn tick(&mut self, cycles: u64) {
        self.pending_cycles += cycles;
        if self.pending_cycles >= self.next_event {
            self.sync();
        }
    }

    fn now(&self) -> u64 {
        self.elapsed + self.pending_cycles
    }

    pub fn cycles_to_next_event(&self) -> u64 {
        self.next_event.saturating_sub(self.pending_cycles)
    }

    fn sync(&mut self) {
        let cycles = std::mem::take(&mut self.pending_cycles);
        self.elapsed += cycles;
        if self.vi.tick(cycles) {
            self.mi.raise(mi::VI);
        }
        self.ai_tick(cycles);
        self.pi_tick(cycles);
        self.si_tick(cycles);
        self.dp_tick();
        self.next_event = self
            .vi
            .cycles_to_next_line()
            .min(self.ai_cycles_to_next_frame())
            .min(self.pi_cycles_to_completion())
            .min(self.si_cycles_to_completion())
            .min(self.dp_cycles_to_completion());
    }

    pub fn set_controller(&mut self, port: usize, controller: Option<Controller>) {
        self.pif.set_controller(port, controller);
    }

    pub fn insert_accessory(&mut self, port: usize, accessory: Option<Accessory>) {
        self.pif.insert_accessory(port, accessory);
    }

    pub fn accessory(&self, port: usize) -> Option<&Accessory> {
        self.pif.accessory(port)
    }

    pub fn set_save(&mut self, save: Option<Save>) {
        self.save = save;
    }

    pub fn save(&self) -> Option<&Save> {
        self.save.as_ref()
    }

    pub fn interrupt_pending(&self) -> bool {
        self.mi.pending()
    }

    fn write_register(&mut self, interface: Interface, index: usize, value: u32) {
        let timed = matches!(interface, Interface::Vi | Interface::Ai);
        if timed {
            self.sync();
        }
        match interface {
            Interface::Mi => self.mi.write(index, value),
            Interface::Vi => {
                if self.vi.write(index, value) {
                    self.mi.clear(mi::VI);
                }
            }
            Interface::Pi => self.write_pi(index, value),
            Interface::Sp => self.write_sp(index, value),
            Interface::Dp => self.write_dp(index, value),
            Interface::Ai => self.write_ai(index, value),
            Interface::Ri => self.registers.ri[index] = value,
            Interface::Si => self.write_si(index, value),
        }
        if timed {
            self.sync();
        }
    }

    #[cfg(test)]
    pub(crate) fn rdram_mut(&mut self) -> &mut Rdram {
        &mut self.rdram
    }

    #[cfg(test)]
    pub(crate) fn rdram(&self) -> &[u8] {
        self.rdram.whole()
    }

    pub fn spawn_rdp(&mut self) {
        if self.stream.is_some() {
            return;
        }
        if let Some(rdp) = self.rdp.take() {
            self.rdram.spawn(rdp);
        }
    }

    pub fn stream_rdp(&mut self) -> bool {
        let Some(rdp) = self.rdp.as_mut().filter(|_| self.rdram.track()) else {
            return false;
        };
        rdp.defer();
        self.stream.get_or_insert_default();
        true
    }

    pub fn stream_field(&mut self) {
        let (Some(stream), Some(rdp)) = (&mut self.stream, &mut self.rdp) else {
            return;
        };
        let scan = self.vi.scan().map(|scan| (scan.range(), scan.words()));
        stream.end_field(&mut self.rdram, rdp, scan);
    }

    pub fn take_stream(&mut self) -> Vec<u8> {
        self.stream
            .as_mut()
            .map(|stream| stream.take())
            .unwrap_or_default()
    }

    pub fn write_back(&mut self, executed: u64, start: usize, data: &[u8]) {
        self.rdram.write_back(executed, start, data);
    }

    pub(crate) fn rdram_size(&self) -> u32 {
        self.rdram.len() as u32
    }

    pub(crate) fn memory(&self) -> (*mut u8, &[u8], &[Cell<u64>]) {
        (self.rdram.pointer(), &self.code, self.rdram.fences())
    }

    pub(crate) fn mark_code(&mut self, page: usize) {
        self.code[page] = 1;
    }

    pub(crate) fn take_dirty(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.dirty)
    }

    fn touch(&mut self, start: usize, length: usize) {
        let first = start >> CODE_PAGE_SHIFT;
        let last = (start + length.max(1) - 1) >> CODE_PAGE_SHIFT;
        for page in first..=last.min(self.code.len().saturating_sub(1)) {
            if self.code[page] != 0 {
                self.code[page] = 0;
                self.dirty.push(page as u32);
            }
        }
    }

    #[inline(always)]
    fn read<const N: usize>(&self, address: u32) -> [u8; N] {
        match self.rdram.load(address as usize) {
            Some(bytes) => bytes,
            None => self.read_mapped(address),
        }
    }

    fn read_mapped<const N: usize>(&self, address: u32) -> [u8; N] {
        match decode(address) {
            Target::Rdram(offset) => self.rdram.load(offset).unwrap_or([0; N]),
            Target::Dmem(offset) => copy(&self.dmem[..], offset),
            Target::Imem(offset) => copy(&self.imem[..], offset),
            Target::CartridgeRom(offset) => match self.pi.latched() {
                Some(word) if N <= 4 => copy(&word, address as usize % 4),
                _ => copy(&self.cartridge, offset),
            },
            Target::PifRam(offset) => copy(&self.pif.ram, offset),
            Target::CartridgeSave(offset) => {
                let mut bytes = [0; N];
                self.read_save(offset, &mut bytes);
                bytes
            }
            Target::Register(interface, index) if N <= 4 => {
                let word = self.register(interface, index).to_be_bytes();
                copy(&word, address as usize % 4)
            }
            Target::OpenBus => open_bus(address),
            Target::Register(..) | Target::RdramRegisters | Target::Unmapped => [0; N],
        }
    }

    #[inline(always)]
    fn write<const N: usize>(&mut self, address: u32, bytes: [u8; N]) {
        let start = address as usize;
        if self.rdram.store(start, bytes) {
            self.touch(start, N);
        } else {
            self.write_mapped(address, bytes);
        }
    }

    fn write_mapped<const N: usize>(&mut self, address: u32, bytes: [u8; N]) {
        match decode(address) {
            Target::Rdram(offset) => {
                self.rdram.store(offset, bytes);
                self.touch(offset, N);
            }
            Target::Dmem(offset) => paste(&mut self.dmem[..], offset, &bytes),
            Target::Imem(offset) => {
                paste(&mut self.imem[..], offset, &bytes);
                self.imem_written |= sp::granules(offset, N);
            }
            Target::PifRam(offset) => {
                paste(&mut self.pif.ram, offset, &bytes);
                self.pif.written(offset, N);
                self.si_start(si::DIRECT_WRITE_CYCLES);
            }
            Target::CartridgeSave(offset) => self.write_save(offset, &bytes),
            Target::Register(interface, index) => {
                let mut word = [0; 4];
                paste(&mut word, address as usize % 4, &bytes[..N.min(4)]);
                self.write_register(interface, index, u32::from_be_bytes(word));
            }
            Target::CartridgeRom(_) => {
                let mut word = [0; 4];
                paste(&mut word, address as usize % 4, &bytes[..N.min(4)]);
                self.pi.latch(address, u32::from_be_bytes(word));
            }
            Target::OpenBus | Target::RdramRegisters | Target::Unmapped => {}
        }
    }
}

impl Bus {
    fn read_save(&self, offset: usize, bytes: &mut [u8]) {
        if let Some(save) = &self.save {
            for (index, byte) in bytes.iter_mut().enumerate() {
                *byte = save.read(offset + index);
            }
        }
    }

    fn write_save(&mut self, offset: usize, bytes: &[u8]) {
        let Some(save) = self.save.as_mut() else {
            return;
        };
        match <[u8; 4]>::try_from(bytes) {
            Ok(word) => save.write_word(offset, u32::from_be_bytes(word)),
            Err(_) => {
                for (index, &byte) in bytes.iter().enumerate() {
                    save.write(offset + index, byte);
                }
            }
        }
    }
}

fn open_bus<const N: usize>(address: u32) -> [u8; N] {
    std::array::from_fn(|index| {
        let byte = address.wrapping_add(index as u32);
        let low = byte & 0xFFFC;
        (low << 16 | low).to_be_bytes()[(byte & 3) as usize]
    })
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
        bytes[0x3E] = b'E';
        for (index, byte) in bytes.iter_mut().enumerate().skip(0x40) {
            *byte = (index % 251) as u8;
        }
        Rom::parse(&bytes).unwrap()
    }

    fn bus() -> Bus {
        Bus::new(&test_rom(), RamSize::Expanded)
    }

    fn show_two_pixels(bus: &mut Bus, origin: u32) {
        bus.write_u32(0x0010_0000, 0xF801_07C1);
        for (index, value) in [2, origin, 2, 0, 0, 0, 0, 0, 0, 2, 4, 0, 0x400, 0x400]
            .into_iter()
            .enumerate()
        {
            bus.write_u32(0x0440_0000 + index as u32 * 4, value);
        }
    }

    #[test]
    fn captures_frames_in_order_with_the_rdp() {
        let mut bus = bus();
        bus.capture_frame();
        assert_eq!(bus.shown_frame(), None);
        show_two_pixels(&mut bus, 0x0010_0000);
        let expected = bus.frame();
        bus.capture_frame();
        assert_eq!(bus.shown_frame(), expected.as_ref());

        bus.spawn_rdp();
        bus.shown = None;
        for _ in 0..3 {
            bus.capture_frame();
        }
        while !bus.capture.is_empty() {
            bus.poll_frame();
        }
        assert_eq!(bus.shown_frame(), expected.as_ref());
        bus.capture_frame();
        bus.settle_frame();
        assert_eq!(bus.shown_frame(), expected.as_ref());

        show_two_pixels(&mut bus, 0x007F_FFFE);
        bus.capture_frame();
        assert!(bus.capture.is_empty());
        assert_eq!(bus.shown_frame().map(|frame| frame.width), Some(2));
    }

    #[test]
    fn streams_the_scanned_framebuffer_with_each_field() {
        use crate::stream::tests::decode;

        let mut bus = bus();
        assert!(bus.stream_rdp());
        show_two_pixels(&mut bus, 0x0010_0000);
        bus.stream_field();

        let records = decode(&bus.take_stream());
        let packet = records[0].batch().unwrap();
        assert_eq!(packet.uploads[0].0, 0x0010_0000);
        assert_eq!(packet.uploads[0].1[..4], [0xF8, 0x01, 0x07, 0xC1]);
        assert_eq!(records[1].field().unwrap()[..3], [2, 2, 2]);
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
    fn latches_cartridge_writes_until_the_pi_is_idle_again() {
        let mut bus = bus();
        let original = bus.read_u32(0x1000_1000);

        bus.write_u8(0x1000_1001, 0xAB);
        assert_eq!(bus.read_u32(0x1000_0000), 0x00AB_0000);
        assert_eq!(bus.read_u32(0x0460_0010) & 0b11, 0b10);

        bus.write_u32(0x1000_1000, 0xDEAD_BEEF);
        assert_eq!(bus.read_u32(0x1000_0000), 0xDEAD_BEEF);
        assert_eq!(bus.read_u16(0x1000_0002), 0xBEEF);
        assert_eq!(bus.read_u64(0x1000_0000), 0x8037_1240_0000_0000);

        bus.tick(1_000);
        assert_eq!(bus.read_u32(0x0460_0010), 0);
        assert_eq!(bus.read_u32(0x1000_0000), 0x8037_1240);
        assert_eq!(bus.read_u32(0x1000_1000), original);
        assert_eq!(bus.read_u32(0x1100_0000), 0);
    }

    #[test]
    fn answers_open_bus_reads_with_the_low_address_half() {
        let mut bus = bus();
        bus.write_u32(0x0500_0508, 0xFFFF_FFFF);

        assert_eq!(bus.read_u32(0x0500_0508), 0x0508_0508);
        assert_eq!(bus.read_u16(0x0600_1236), 0x1234);
        assert_eq!(bus.read_u8(0x07FF_FFFF), 0xFC);
        assert_eq!(bus.read_u32(0x04FF_FFFC), 0);
    }

    #[test]
    fn accesses_registers_as_whole_words() {
        let mut bus = bus();

        bus.write_u32(0x0480_000C, 0x0000_00AA);
        bus.write_u8(0x0440_0002, 0x12);
        bus.write_u16(0x0470_0006, 0x3456);
        bus.write_u64(0x0470_0000, 0x1122_3344_5566_7788);

        assert_eq!(bus.register(Interface::Si, 3), 0x0000_00AA);
        assert_eq!(bus.read_u32(0x0480_004C), 0x0000_00AA);
        assert_eq!(bus.read_u8(0x0480_000F), 0xAA);
        assert_eq!(bus.register(Interface::Vi, 0), 0x0000_1200);
        assert_eq!(bus.register(Interface::Ri, 1), 0x0000_3456);
        assert_eq!(bus.register(Interface::Ri, 0), 0x1122_3344);
        assert_eq!(bus.read_u64(0x0480_000C), 0);
    }

    #[test]
    fn keeps_each_interface_apart() {
        let mut bus = bus();

        for (index, address) in [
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
            bus.write_u32(address, (index as u32 + 1) * 8);
        }

        assert_eq!(
            [
                Interface::Dp,
                Interface::Mi,
                Interface::Vi,
                Interface::Ai,
                Interface::Pi,
                Interface::Ri,
                Interface::Si,
            ]
            .map(|interface| bus.register(interface, 0)),
            [8, 16, 24, 0, 40, 48, 56]
        );
    }

    #[test]
    fn raises_the_vi_interrupt_until_v_current_is_written() {
        let mut bus = bus();
        bus.write_u32(0x0440_0000, 2);
        bus.write_u32(0x0440_000C, 2);
        bus.write_u32(0x0430_000C, 1 << 7);

        bus.tick(5958);

        assert_eq!(bus.register(Interface::Mi, 2), 1 << 3);
        assert!(bus.interrupt_pending());

        bus.write_u32(0x0440_0010, 0);

        assert_eq!(bus.register(Interface::Mi, 2), 0);
        assert!(!bus.interrupt_pending());
    }

    #[test]
    fn drops_writes_that_overflow_rsp_memory() {
        let mut bus = bus();

        bus.write_u64(0x0400_0FFC, u64::MAX);

        assert_eq!(bus.read_u32(0x0400_0FFC), 0);
    }

    #[test]
    fn ignores_unmapped_areas_and_rdram_registers() {
        let mut bus = bus();

        for address in [0x03F0_0000, 0x0490_0000, 0x0090_0000] {
            bus.write_u32(address, 0x1234_5678);

            assert_eq!(bus.read_u32(address), 0, "{address:#010X}");
        }
        assert_eq!(
            bus.rdram(),
            Bus::new(&test_rom(), RamSize::Expanded).rdram()
        );
    }
}
