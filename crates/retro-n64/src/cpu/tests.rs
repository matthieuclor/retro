use super::{
    cop0::{
        BAD_VADDR, CAUSE, CAUSE_BRANCH_DELAY, CAUSE_RCP, CAUSE_TIMER, COMPARE, CONFIG, COUNT, EPC,
        ERROR_EPC, LLADDR, PRID, STATUS, STATUS_BEV, STATUS_ERL, STATUS_EXL, STATUS_IE,
    },
    *,
};
use super::{
    cop0::{CONTEXT, ENTRY_HI, ENTRY_LO0, ENTRY_LO1, INDEX},
    tlb::Entry,
};
use crate::{RamSize, bus::tests::test_rom};

pub(crate) const IMAGE_SIZE: usize = size_of::<Cpu>();

fn put(image: &mut [u8], offset: u32, bytes: &[u8]) {
    image[offset as usize..offset as usize + bytes.len()].copy_from_slice(bytes);
}

fn take<const N: usize>(image: &[u8], offset: u32) -> [u8; N] {
    image[offset as usize..offset as usize + N]
        .try_into()
        .unwrap()
}

impl Cpu {
    pub(crate) fn image(&self) -> Vec<u8> {
        let mut image = vec![0; IMAGE_SIZE];
        let (values, control) = self.fpu.raw();
        for index in 0..32 {
            put(
                &mut image,
                GPR_OFFSET + 8 * index,
                &self.gpr[index as usize].to_le_bytes(),
            );
            put(
                &mut image,
                FPR_OFFSET + 8 * index,
                &values[index as usize].to_le_bytes(),
            );
        }
        for (offset, value) in [
            (HI_OFFSET, self.hi),
            (LO_OFFSET, self.lo),
            (PC_OFFSET, self.pc),
            (NEXT_PC_OFFSET, self.next_pc),
            (STATUS_OFFSET, self.cop0.read(STATUS)),
        ] {
            put(&mut image, offset, &value.to_le_bytes());
        }
        put(&mut image, FCSR_OFFSET, &control.to_le_bytes());
        image[DELAY_SLOT_OFFSET as usize] = u8::from(self.delay_slot);
        put(&mut image, INSTRUCTION_CACHE_OFFSET, &self.caches.raw());
        for (index, entry) in self.pages.raw().iter().enumerate() {
            for (half, word) in entry.iter().enumerate() {
                let offset = PAGES_OFFSET + 8 * index as u32 + 4 * half as u32;
                put(&mut image, offset, &word.to_le_bytes());
            }
        }
        image
    }

    pub(crate) fn warm(&mut self, address: u32, length: usize) {
        for index in 0..length as u32 {
            let address = address + 4 * index;
            self.caches
                .fetch(sign_extend_word(u64::from(address)), address & 0x1FFF_FFFF);
        }
    }

    pub(crate) fn restore(&mut self, image: &[u8]) {
        let word = |offset: u32| u64::from_le_bytes(take(image, offset));
        self.gpr = std::array::from_fn(|index| word(GPR_OFFSET + 8 * index as u32));
        let values = std::array::from_fn(|index| word(FPR_OFFSET + 8 * index as u32));
        self.fpu
            .set_raw(values, u32::from_le_bytes(take(image, FCSR_OFFSET)));
        [self.hi, self.lo, self.pc, self.next_pc] =
            [HI_OFFSET, LO_OFFSET, PC_OFFSET, NEXT_PC_OFFSET].map(word);
        self.cop0.set(STATUS, word(STATUS_OFFSET));
        self.delay_slot = image[DELAY_SLOT_OFFSET as usize] != 0;
        let caches = INSTRUCTION_CACHE_OFFSET as usize;
        self.caches
            .set_raw(&image[caches..caches + 8 * cache::LINES]);
        self.pages.set_raw(std::array::from_fn(|index| {
            std::array::from_fn(|half| {
                u32::from_le_bytes(take(
                    image,
                    PAGES_OFFSET + 8 * index as u32 + 4 * half as u32,
                ))
            })
        }));
    }
}

#[test]
fn lays_out_the_registers_for_compiled_code() {
    use std::mem::offset_of;

    assert_eq!(offset_of!(Cpu, gpr) as u32, GPR_OFFSET);
    assert_eq!(offset_of!(Cpu, hi) as u32, HI_OFFSET);
    assert_eq!(offset_of!(Cpu, lo) as u32, LO_OFFSET);
    assert_eq!(offset_of!(Cpu, pc) as u32, PC_OFFSET);
    assert_eq!(offset_of!(Cpu, next_pc) as u32, NEXT_PC_OFFSET);
    assert_eq!(offset_of!(Cpu, delay_slot) as u32, DELAY_SLOT_OFFSET);

    let mut cpu = Cpu::boot(0x8000_0400);
    cpu.gpr[5] = 0x0123_4567_89AB_CDEF;
    cpu.delay_slot = true;
    cpu.fpu
        .set_raw(std::array::from_fn(|index| index as u64 * 3), 0x0080_0000);
    let image = cpu.image();
    let mut copy = Cpu::boot(0);
    copy.restore(&image);

    assert_eq!(image.len(), IMAGE_SIZE);
    assert_eq!(copy.image(), image);
    assert_eq!(copy.fpu, cpu.fpu);
    assert_eq!(copy.cop0.read(STATUS), cpu.cop0.read(STATUS));
}

#[test]
fn predicts_which_memory_the_next_instruction_reaches() {
    let mut bus = Bus::new(&test_rom(), RamSize::Base);
    let range = 0x0400_0000..0x0420_0000;
    bus.write_u32(0x1000, immediate(0x23, 1, 2, 0x10));
    bus.write_u32(0x1004, immediate(0x0D, 0, 2, 1));
    let mut cpu = Cpu::boot(0x8000_1000);
    let mut reaches = |pc: u64, base: u64| {
        cpu.pc = pc;
        cpu.gpr[1] = base;
        cpu.reaches(&bus, &range)
    };

    assert!(!reaches(0x0000_1000, 0));
    assert!(reaches(0xFFFF_FFFF_A400_0000, 0));
    assert!(reaches(0xFFFF_FFFF_8000_1000, 0xFFFF_FFFF_A404_0000));
    assert!(!reaches(0xFFFF_FFFF_8000_1000, 0xFFFF_FFFF_8000_2000));
    assert!(!reaches(0xFFFF_FFFF_8000_1004, 0xFFFF_FFFF_A404_0000));
}

pub(super) const PROGRAM: u32 = 0x8000_1000;
pub(super) const DATA: u64 = 0xFFFF_FFFF_8000_2000;
pub(super) const VECTOR: u64 = 0xFFFF_FFFF_8000_0180;
const NOP: u32 = 0;
const ERET: u32 = 0x4200_0018;

fn special(funct: u32, rs: u32, rt: u32, rd: u32, sa: u32) -> u32 {
    (rs << 21) | (rt << 16) | (rd << 11) | (sa << 6) | funct
}

pub(super) fn immediate(opcode: u32, rs: u32, rt: u32, value: u16) -> u32 {
    (opcode << 26) | (rs << 21) | (rt << 16) | u32::from(value)
}

fn regimm(code: u32, rs: u32, value: u16) -> u32 {
    immediate(0x01, rs, code, value)
}

fn jump(opcode: u32, target: u32) -> u32 {
    (opcode << 26) | ((target >> 2) & 0x03FF_FFFF)
}

fn cop0(operation: u32, rt: u32, rd: u32) -> u32 {
    (0x10 << 26) | (operation << 21) | (rt << 16) | (rd << 11)
}

pub(super) struct Machine {
    pub(super) cpu: Cpu,
    pub(super) bus: Bus,
}

impl Machine {
    pub(super) fn new(program: &[u32]) -> Self {
        let mut bus = Bus::new(&test_rom(), RamSize::Base);
        for (index, word) in program.iter().enumerate() {
            bus.write_u32(0x1000 + index as u32 * 4, *word);
        }
        let mut cpu = Cpu::boot(PROGRAM);
        cpu.warm(PROGRAM, program.len());
        Self { cpu, bus }
    }

    pub(super) fn with(mut self, registers: &[(usize, u64)]) -> Self {
        for (register, value) in registers {
            self.cpu.gpr[*register] = *value;
        }
        self
    }

    pub(super) fn run(mut self, steps: usize) -> Self {
        for _ in 0..steps {
            self.cpu.step(&mut self.bus);
        }
        self
    }

    pub(super) fn cause_code(&self) -> u64 {
        (self.cpu.cop0.read(CAUSE) >> 2) & 0x1F
    }
}

fn one(instruction: u32, rs: u64, rt: u64) -> Machine {
    Machine::new(&[instruction])
        .with(&[(1, rs), (2, rt), (3, 0xDEAD)])
        .run(1)
}

#[test]
fn boots_at_the_entry_with_the_documented_stack() {
    let cpu = Cpu::boot(PROGRAM);

    assert_eq!(cpu.pc(), 0xFFFF_FFFF_8000_1000);
    assert_eq!(cpu.gpr(29), 0xFFFF_FFFF_A400_1FF0);
    assert_eq!(cpu.cop0.read(STATUS), 0x2410_00E0);
    assert_eq!(cpu.cop0.read(CONFIG), 0x7006_E463);
}

#[test]
fn resumes_at_the_entry_with_the_time_already_spent_booting() {
    let cpu = Cpu::resume(PROGRAM, 23_437_500);

    assert_eq!(cpu.pc(), 0xFFFF_FFFF_8000_1000);
    assert_eq!(cpu.cop0.read(COUNT), 23_437_500);
}

#[test]
fn computes_immediate_instructions() {
    for (instruction, rs, expected) in [
        (immediate(0x08, 1, 3, 0xFFFF), 5, 4),
        (immediate(0x09, 1, 3, 1), 0x7FFF_FFFF, 0xFFFF_FFFF_8000_0000),
        (immediate(0x0A, 1, 3, 0xFFFF), u64::MAX - 1, 1),
        (immediate(0x0A, 1, 3, 1), 1, 0),
        (immediate(0x0B, 1, 3, 0xFFFF), 5, 1),
        (immediate(0x0B, 1, 3, 2), 5, 0),
        (immediate(0x0C, 1, 3, 0x0F0F), 0xFFFF, 0x0F0F),
        (immediate(0x0D, 1, 3, 0x0F00), 0x00F0, 0x0FF0),
        (immediate(0x0E, 1, 3, 0xFFFF), 0x00FF, 0xFF00),
        (immediate(0x0F, 0, 3, 0x8001), 0, 0xFFFF_FFFF_8001_0000),
        (immediate(0x18, 1, 3, 0xFFFF), 0x1_0000_0000, 0xFFFF_FFFF),
        (immediate(0x19, 1, 3, 1), u64::MAX, 0),
    ] {
        let machine = one(instruction, rs, 0);

        assert_eq!(machine.cpu.gpr(3), expected, "{:08X}", instruction);
    }
}

#[test]
fn computes_register_instructions() {
    let low = 0xFFFF_FFFF_8000_0001_u64;
    for (funct, sa, rs, rt, expected) in [
        (0x00, 4, 0, 0x1234_5678, 0x2345_6780),
        (0x00, 1, 0, 0x4000_0000, 0xFFFF_FFFF_8000_0000),
        (0x02, 4, 0, low, 0x0800_0000),
        (0x03, 4, 0, low, 0xFFFF_FFFF_F800_0000),
        (0x03, 4, 0, 0x1_0000_0010, 0x1000_0001),
        (0x04, 0, 36, 1, 16),
        (0x06, 0, 36, 0x80, 8),
        (0x07, 0, 4, low, 0xFFFF_FFFF_F800_0000),
        (0x14, 0, 68, 1, 16),
        (0x16, 0, 68, 0x80, 8),
        (0x17, 0, 4, u64::MAX << 8, u64::MAX << 4),
        (0x21, 0, 0x7FFF_FFFF, 1, 0xFFFF_FFFF_8000_0000),
        (0x20, 0, 2, 3, 5),
        (0x22, 0, 5, 3, 2),
        (0x23, 0, 0, 1, u64::MAX),
        (0x24, 0, 0b1100, 0b1010, 0b1000),
        (0x25, 0, 0b1100, 0b1010, 0b1110),
        (0x26, 0, 0b1100, 0b1010, 0b0110),
        (0x27, 0, 0, 1, u64::MAX - 1),
        (0x2A, 0, u64::MAX, 0, 1),
        (0x2A, 0, 0, u64::MAX, 0),
        (0x2B, 0, 0, u64::MAX, 1),
        (0x2B, 0, u64::MAX, 0, 0),
        (0x2C, 0, 1 << 40, 1, (1 << 40) + 1),
        (0x2D, 0, u64::MAX, 2, 1),
        (0x2E, 0, 1 << 40, 1, (1 << 40) - 1),
        (0x2F, 0, 0, 1, u64::MAX),
        (0x38, 4, 0, 1 << 40, 1 << 44),
        (0x3A, 4, 0, 1 << 40, 1 << 36),
        (0x3B, 4, 0, u64::MAX << 8, u64::MAX << 4),
        (0x3C, 4, 0, 1, 1 << 36),
        (0x3E, 4, 0, 1 << 63, 1 << 27),
        (0x3F, 4, 0, 1 << 63, u64::MAX << 27),
    ] {
        let machine = one(special(funct, 1, 2, 3, sa), rs, rt);

        assert_eq!(machine.cpu.gpr(3), expected, "{funct:#X}");
    }
}

#[test]
fn raises_overflow_without_writing_the_result() {
    for (instruction, rs, rt) in [
        (special(0x20, 1, 2, 3, 0), 0x7FFF_FFFF, 1),
        (special(0x22, 1, 2, 3, 0), 0xFFFF_FFFF_8000_0000, 1),
        (special(0x2C, 1, 2, 3, 0), i64::MAX as u64, 1),
        (special(0x2E, 1, 2, 3, 0), i64::MIN as u64, 1),
        (immediate(0x08, 1, 3, 1), 0x7FFF_FFFF, 0),
        (immediate(0x18, 1, 3, 1), i64::MAX as u64, 0),
    ] {
        let machine = one(instruction, rs, rt);

        assert_eq!(machine.cpu.gpr(3), 0xDEAD, "{instruction:08X}");
        assert_eq!(machine.cause_code(), 12);
        assert_eq!(machine.cpu.pc(), VECTOR);
        assert_eq!(machine.cpu.cop0.read(EPC), 0xFFFF_FFFF_8000_1000);
    }
}

#[test]
fn multiplies_and_divides() {
    let minimum = 0xFFFF_FFFF_8000_0000_u64;
    for (funct, rs, rt, hi, lo) in [
        (0x18, u64::MAX, 3, u64::MAX, u64::MAX - 2),
        (0x19, 0xFFFF_FFFF, 2, 1, u64::MAX - 1),
        (0x1A, 7, 2, 1, 3),
        (0x1A, 7, 0, 7, u64::MAX),
        (0x1A, u64::MAX, 0, u64::MAX, 1),
        (0x1A, minimum, u64::MAX, 0, minimum),
        (0x1B, 7, 2, 1, 3),
        (0x1B, 0xFFFF_FFFF, 0, u64::MAX, u64::MAX),
        (0x1C, u64::MAX, 3, u64::MAX, u64::MAX - 2),
        (0x1D, u64::MAX, 2, 1, u64::MAX - 1),
        (0x1E, (-7_i64) as u64, 2, u64::MAX, (-3_i64) as u64),
        (0x1E, 7, 0, 7, u64::MAX),
        (0x1E, u64::MAX, 0, u64::MAX, 1),
        (0x1F, 7, 2, 1, 3),
        (0x1F, 9, 0, 9, u64::MAX),
    ] {
        let machine = one(special(funct, 1, 2, 0, 0), rs, rt);

        assert_eq!((machine.cpu.hi, machine.cpu.lo), (hi, lo), "{funct:#X}");
    }
}

#[test]
fn moves_hi_and_lo() {
    let machine = Machine::new(&[
        special(0x11, 1, 0, 0, 0),
        special(0x13, 2, 0, 0, 0),
        special(0x10, 0, 0, 3, 0),
        special(0x12, 0, 0, 4, 0),
    ])
    .with(&[(1, 11), (2, 22)])
    .run(4);

    assert_eq!((machine.cpu.gpr(3), machine.cpu.gpr(4)), (11, 22));
}

#[test]
fn keeps_register_zero_at_zero() {
    let machine = one(immediate(0x0D, 0, 0, 0x1234), 0, 0);

    assert_eq!(machine.cpu.gpr(0), 0);
}

#[test]
fn executes_the_delay_slot_of_taken_and_untaken_branches() {
    for (instruction, rs, rt, taken) in [
        (immediate(0x04, 1, 2, 3), 1, 1, true),
        (immediate(0x04, 1, 2, 3), 1, 2, false),
        (immediate(0x05, 1, 2, 3), 1, 2, true),
        (immediate(0x06, 1, 0, 3), 0, 0, true),
        (immediate(0x07, 1, 0, 3), 1, 0, true),
        (regimm(0x00, 1, 3), u64::MAX, 0, true),
        (regimm(0x01, 1, 3), 0, 0, true),
        (regimm(0x10, 1, 3), u64::MAX, 0, true),
        (regimm(0x11, 1, 3), u64::MAX, 0, false),
    ] {
        let machine = Machine::new(&[instruction, immediate(0x0D, 0, 5, 7)])
            .with(&[(1, rs), (2, rt)])
            .run(2);
        let expected = if taken { 0x1010 } else { 0x1008 };

        assert_eq!(machine.cpu.gpr(5), 7, "{instruction:08X}");
        assert_eq!(
            machine.cpu.pc(),
            0xFFFF_FFFF_8000_0000 | expected,
            "{instruction:08X}"
        );
    }
}

#[test]
fn skips_the_delay_slot_of_untaken_likely_branches() {
    for (instruction, rs, taken) in [
        (immediate(0x14, 1, 2, 3), 1, true),
        (immediate(0x14, 1, 2, 3), 2, false),
        (immediate(0x15, 1, 2, 3), 1, false),
        (immediate(0x16, 1, 0, 3), 1, false),
        (immediate(0x17, 1, 0, 3), 0, false),
        (regimm(0x02, 1, 3), 0, false),
        (regimm(0x03, 1, 3), u64::MAX, false),
        (regimm(0x12, 1, 3), 0, false),
        (regimm(0x13, 1, 3), 0, true),
    ] {
        let machine = Machine::new(&[instruction, immediate(0x0D, 0, 5, 7)])
            .with(&[(1, rs), (2, 1)])
            .run(1);

        if taken {
            assert_eq!(machine.cpu.pc(), 0xFFFF_FFFF_8000_1004, "{instruction:08X}");
            assert_eq!(machine.cpu.next_pc, 0xFFFF_FFFF_8000_1010);
        } else {
            assert_eq!(machine.cpu.pc(), 0xFFFF_FFFF_8000_1008, "{instruction:08X}");
        }
    }
}

#[test]
fn links_the_return_address() {
    let bltzal = Machine::new(&[regimm(0x10, 1, 3)]).with(&[(1, 0)]).run(1);
    let jal = Machine::new(&[jump(0x03, 0x0000_3000), NOP]).run(2);
    let jalr = Machine::new(&[special(0x09, 4, 0, 4, 0), NOP])
        .with(&[(4, 0xFFFF_FFFF_8000_4000)])
        .run(2);
    let j = Machine::new(&[jump(0x02, 0x0000_3000), NOP]).run(2);
    let jr = Machine::new(&[special(0x08, 4, 0, 0, 0), NOP])
        .with(&[(4, 0xFFFF_FFFF_8000_5000)])
        .run(2);

    assert_eq!(bltzal.cpu.gpr(31), 0xFFFF_FFFF_8000_1008);
    assert_eq!(jal.cpu.gpr(31), 0xFFFF_FFFF_8000_1008);
    assert_eq!(jal.cpu.pc(), 0xFFFF_FFFF_8000_3000);
    assert_eq!(jalr.cpu.gpr(4), 0xFFFF_FFFF_8000_1008);
    assert_eq!(jalr.cpu.pc(), 0xFFFF_FFFF_8000_4000);
    assert_eq!(j.cpu.pc(), 0xFFFF_FFFF_8000_3000);
    assert_eq!(jr.cpu.pc(), 0xFFFF_FFFF_8000_5000);
}

#[test]
fn loads_and_stores_every_width() {
    let mut machine = Machine::new(&[
        immediate(0x3F, 1, 2, 0),
        immediate(0x20, 1, 3, 0),
        immediate(0x24, 1, 4, 0),
        immediate(0x21, 1, 5, 2),
        immediate(0x25, 1, 6, 2),
        immediate(0x23, 1, 7, 4),
        immediate(0x27, 1, 8, 4),
        immediate(0x37, 1, 9, 0),
        immediate(0x28, 1, 2, 8),
        immediate(0x29, 1, 2, 10),
        immediate(0x2B, 1, 2, 12),
    ])
    .with(&[(1, DATA), (2, 0x8182_8384_8586_8788)])
    .run(11);

    assert_eq!(machine.cpu.gpr(3), 0xFFFF_FFFF_FFFF_FF81);
    assert_eq!(machine.cpu.gpr(4), 0x81);
    assert_eq!(machine.cpu.gpr(5), 0xFFFF_FFFF_FFFF_8384);
    assert_eq!(machine.cpu.gpr(6), 0x8384);
    assert_eq!(machine.cpu.gpr(7), 0xFFFF_FFFF_8586_8788);
    assert_eq!(machine.cpu.gpr(8), 0x8586_8788);
    assert_eq!(machine.cpu.gpr(9), 0x8182_8384_8586_8788);
    assert_eq!(machine.bus.read_u64(0x2008), 0x8800_8788_8586_8788);
    machine.bus.write_u32(0x2000, 0);
}

#[test]
fn merges_unaligned_words_and_doublewords() {
    let memory = 0x0011_2233_4455_6677_u64;
    let register = 0xAABB_CCDD_EEFF_1122_u64;
    for (opcode, offset, expected) in [
        (0x22, 1, 0x1122_3322),
        (0x22, 0, 0x0011_2233),
        (0x26, 2, 0xFFFF_FFFF_EE00_1122),
        (0x26, 3, 0x0011_2233),
        (0x1A, 3, 0x3344_5566_77FF_1122),
        (0x1A, 0, memory),
        (0x1B, 4, 0xAABB_CC00_1122_3344),
        (0x1B, 7, memory),
    ] {
        let machine =
            Machine::new(&[immediate(opcode, 1, 2, offset)]).with(&[(1, DATA), (2, register)]);
        let mut machine = machine;
        machine.bus.write_u64(0x2000, memory);
        let machine = machine.run(1);

        assert_eq!(machine.cpu.gpr(2), expected, "{opcode:#X} {offset}");
    }

    for (opcode, offset, expected) in [
        (0x2A, 1, 0x00EE_FF11_4455_6677),
        (0x2A, 0, 0xEEFF_1122_4455_6677),
        (0x2E, 2, 0xFF11_2233_4455_6677),
        (0x2E, 3, 0xEEFF_1122_4455_6677),
        (0x2C, 3, 0x0011_22AA_BBCC_DDEE),
        (0x2C, 0, register),
        (0x2D, 4, 0xDDEE_FF11_2255_6677),
        (0x2D, 7, register),
    ] {
        let mut machine =
            Machine::new(&[immediate(opcode, 1, 2, offset)]).with(&[(1, DATA), (2, register)]);
        machine.bus.write_u64(0x2000, memory);
        let machine = machine.run(1);

        assert_eq!(
            machine.bus.read_u64(0x2000),
            expected,
            "{opcode:#X} {offset}"
        );
    }
}

#[test]
fn stores_conditionally_after_a_linked_load() {
    let linked = Machine::new(&[
        immediate(0x30, 1, 3, 0),
        immediate(0x38, 1, 2, 0),
        immediate(0x34, 1, 4, 8),
        immediate(0x3C, 1, 5, 8),
    ])
    .with(&[(1, DATA), (2, 0x1234), (5, 0x5678)])
    .run(4);
    let unlinked = Machine::new(&[immediate(0x38, 1, 2, 0), immediate(0x3C, 1, 5, 8)])
        .with(&[(1, DATA), (2, 0x1234), (5, 0x5678)])
        .run(2);

    assert_eq!(linked.cpu.gpr(2), 1);
    assert_eq!(linked.cpu.gpr(5), 1);
    assert_eq!(linked.bus.read_u32(0x2000), 0x1234);
    assert_eq!(linked.bus.read_u64(0x2008), 0x5678);
    assert_eq!(linked.cpu.cop0.read(LLADDR), 0x200);
    assert_eq!(unlinked.cpu.gpr(2), 0);
    assert_eq!(unlinked.cpu.gpr(5), 0);
    assert_eq!(unlinked.bus.read_u64(0x2000), 0);
    assert_eq!(unlinked.bus.read_u64(0x2008), 0);
}

#[test]
fn raises_address_errors_and_tlb_misses() {
    for (instruction, base, code, bad_address) in [
        (immediate(0x23, 1, 3, 1), DATA, 4, DATA + 1),
        (immediate(0x2B, 1, 3, 2), DATA, 5, DATA + 2),
        (immediate(0x23, 1, 3, 0), 0x1_0000_0000, 4, 0x1_0000_0000),
        (immediate(0x23, 1, 3, 0), 0x1000, 2, 0x1000),
        (immediate(0x2B, 1, 3, 0), 0x1000, 3, 0x1000),
    ] {
        let machine = one(instruction, base, 0);
        let vector = if code < 4 {
            0xFFFF_FFFF_8000_0000
        } else {
            VECTOR
        };

        assert_eq!(machine.cause_code(), code, "{instruction:08X}");
        assert_eq!(machine.cpu.cop0.read(BAD_VADDR), bad_address);
        assert_eq!(machine.cpu.pc(), vector);
        assert_eq!(machine.cpu.gpr(3), 0xDEAD);
    }
}

#[test]
fn raises_an_address_error_when_fetching_a_misaligned_pc() {
    let machine = Machine::new(&[special(0x08, 4, 0, 0, 0), NOP])
        .with(&[(4, 0xFFFF_FFFF_8000_3002)])
        .run(3);

    assert_eq!(machine.cause_code(), 4);
    assert_eq!(machine.cpu.cop0.read(EPC), 0xFFFF_FFFF_8000_3002);
    assert_eq!(machine.cpu.pc(), VECTOR);
}

#[test]
fn records_the_branch_delay_of_a_faulting_instruction() {
    let machine = Machine::new(&[immediate(0x04, 0, 0, 3), special(0x0C, 0, 0, 0, 0)]).run(2);

    assert_eq!(machine.cause_code(), 8);
    assert_eq!(machine.cpu.cop0.read(EPC), 0xFFFF_FFFF_8000_1000);
    assert_ne!(machine.cpu.cop0.read(CAUSE) & CAUSE_BRANCH_DELAY, 0);
}

#[test]
fn keeps_the_first_exception_return_address_when_nested() {
    let mut machine = Machine::new(&[special(0x0D, 0, 0, 0, 0)]);
    machine.cpu.cop0.set(STATUS, STATUS_EXL);
    machine.cpu.cop0.set(EPC, 0x1234);
    let machine = machine.run(1);

    assert_eq!(machine.cause_code(), 9);
    assert_eq!(machine.cpu.cop0.read(EPC), 0x1234);
    assert_eq!(machine.cpu.pc(), VECTOR);
}

#[test]
fn uses_the_bootstrap_vectors_while_bev_is_set() {
    let mut machine = Machine::new(&[special(0x0C, 0, 0, 0, 0)]);
    machine.cpu.cop0.set(STATUS, STATUS_BEV);
    let machine = machine.run(1);

    assert_eq!(machine.cpu.pc(), 0xFFFF_FFFF_BFC0_0380);
}

#[test]
fn traps_only_when_the_condition_holds() {
    for (instruction, rs, rt, traps) in [
        (special(0x30, 1, 2, 0, 0), 2, 1, true),
        (special(0x30, 1, 2, 0, 0), 1, 2, false),
        (special(0x31, 1, 2, 0, 0), u64::MAX, 1, true),
        (special(0x32, 1, 2, 0, 0), u64::MAX, 1, true),
        (special(0x33, 1, 2, 0, 0), 1, u64::MAX, true),
        (special(0x34, 1, 2, 0, 0), 3, 3, true),
        (special(0x36, 1, 2, 0, 0), 3, 4, true),
        (regimm(0x08, 1, 0xFFFF), 0, 0, true),
        (regimm(0x09, 1, 1), 1, 0, true),
        (regimm(0x0A, 1, 0), u64::MAX, 0, true),
        (regimm(0x0B, 1, 0xFFFF), 1, 0, true),
        (regimm(0x0C, 1, 5), 5, 0, true),
        (regimm(0x0E, 1, 5), 4, 0, true),
    ] {
        let machine = one(instruction, rs, rt);
        let trapped = machine.cpu.pc() == VECTOR && machine.cause_code() == 13;

        assert_eq!(trapped, traps, "{instruction:08X}");
    }
}

#[test]
fn rejects_reserved_instructions() {
    for instruction in [
        0x4C00_0000,
        special(0x01, 0, 0, 0, 0),
        regimm(0x04, 0, 0),
        cop0(0x02, 0, 0),
    ] {
        let machine = one(instruction, 0, 0);

        assert_eq!(machine.cause_code(), 10, "{instruction:08X}");
    }
}

#[test]
fn ignores_cache_and_sync() {
    let machine = Machine::new(&[0xBC00_0000, special(0x0F, 0, 0, 0, 0)]).run(2);

    assert_eq!(machine.cpu.pc(), 0xFFFF_FFFF_8000_1008);
}

#[test]
fn moves_coprocessor_0_registers() {
    let machine = Machine::new(&[
        cop0(0x04, 1, EPC as u32),
        cop0(0x00, 3, EPC as u32),
        cop0(0x05, 2, ERROR_EPC as u32),
        cop0(0x01, 4, ERROR_EPC as u32),
        cop0(0x00, 5, PRID as u32),
    ])
    .with(&[(1, 0x8000_0000), (2, 0x1_2345_6789)])
    .run(5);

    assert_eq!(machine.cpu.gpr(3), 0xFFFF_FFFF_8000_0000);
    assert_eq!(machine.cpu.gpr(4), 0x1_2345_6789);
    assert_eq!(machine.cpu.gpr(5), 0x0B22);
}

#[test]
fn returns_from_exceptions_and_errors() {
    let mut exception = Machine::new(&[immediate(0x30, 1, 2, 0), ERET]).with(&[(1, DATA)]);
    exception.cpu.cop0.set(STATUS, STATUS_EXL);
    exception.cpu.cop0.set(EPC, 0xFFFF_FFFF_8000_3000);
    let exception = exception.run(2);
    let mut error = Machine::new(&[ERET]);
    error.cpu.cop0.set(STATUS, STATUS_ERL | STATUS_EXL);
    error.cpu.cop0.set(ERROR_EPC, 0xFFFF_FFFF_8000_4000);
    let error = error.run(1);

    assert_eq!(exception.cpu.pc(), 0xFFFF_FFFF_8000_3000);
    assert_eq!(exception.cpu.cop0.read(STATUS), 0);
    assert!(!exception.cpu.ll_bit);
    assert_eq!(error.cpu.pc(), 0xFFFF_FFFF_8000_4000);
    assert_eq!(error.cpu.cop0.read(STATUS), STATUS_EXL);
}

const TLBR: u32 = 0x4200_0001;
const TLBWI: u32 = 0x4200_0002;
const TLBWR: u32 = 0x4200_0006;
const TLBP: u32 = 0x4200_0008;

#[test]
fn writes_reads_and_probes_tlb_entries() {
    let mut machine = Machine::new(&[
        cop0(0x04, 1, 0),
        cop0(0x04, 2, 10),
        cop0(0x04, 3, 2),
        cop0(0x04, 0, 3),
        cop0(0x04, 0, 5),
        TLBWI,
        immediate(0x23, 4, 5, 0x10),
        cop0(0x04, 0, 0),
        TLBP,
        cop0(0x04, 0, 10),
        TLBR,
        cop0(0x04, 6, 10),
        TLBP,
        0x4200_0003,
    ])
    .with(&[
        (1, 3),
        (2, 0x0040_0005),
        (3, 0x86),
        (4, 0x0040_0000),
        (6, 0x0080_0005),
    ]);
    machine.bus.write_u32(0x2010, 0x1234_5678);

    let machine = machine.run(7);
    assert_eq!(machine.cpu.gpr(5), 0x1234_5678);

    let machine = machine.run(4);
    assert_eq!(machine.cpu.cop0.read(INDEX), 3);
    assert_eq!(machine.cpu.cop0.read(ENTRY_HI), 0x0040_0005);
    assert_eq!(machine.cpu.cop0.read(ENTRY_LO0), 0x86);
    assert_eq!(machine.cpu.cop0.read(ENTRY_LO1), 0);

    let machine = machine.run(3);
    assert_eq!(machine.cpu.cop0.read(INDEX), 0x8000_0003);
    assert_eq!(machine.cpu.pc(), 0xFFFF_FFFF_8000_1038);
}

#[test]
fn writes_the_entry_chosen_by_random() {
    let mut machine = Machine::new(&[cop0(0x04, 1, 10), TLBWR]).with(&[(1, 0x0000_6000)]);
    machine.cpu.cop0.write(ENTRY_LO0, 0x86);

    let machine = machine.run(2);

    assert_eq!(machine.cpu.tlb.read(29).entry_hi, 0x6000);
    assert_eq!(machine.cpu.tlb.read(29).entry_lo0, 0x86);
}

#[test]
fn raises_tlb_exceptions_with_the_failed_page() {
    for (instruction, address, code, vector) in [
        (immediate(0x23, 1, 3, 0), 0x0040_1000, 2, VECTOR),
        (immediate(0x2B, 1, 3, 0), 0x0040_0FFC, 1, VECTOR),
        (
            immediate(0x23, 1, 3, 0),
            0x7FFF_E000,
            2,
            0xFFFF_FFFF_8000_0000,
        ),
    ] {
        let mut machine = Machine::new(&[instruction]).with(&[(1, address), (3, 0xDEAD)]);
        machine.cpu.cop0.write(ENTRY_HI, 0x07);
        machine.cpu.tlb.write(
            0,
            Entry {
                page_mask: 0,
                entry_hi: 0x0040_0007,
                entry_lo0: 0x82,
                entry_lo1: 0x80,
            },
        );

        let machine = machine.run(1);

        assert_eq!(machine.cause_code(), code, "{address:#X}");
        assert_eq!(machine.cpu.pc(), vector);
        assert_eq!(machine.cpu.gpr(3), 0xDEAD);
        assert_eq!(machine.cpu.cop0.read(BAD_VADDR), address);
        assert_eq!(machine.cpu.cop0.read(ENTRY_HI), address & !0x1FFF | 0x07);
        assert_eq!(machine.cpu.cop0.read(CONTEXT), (address >> 13) << 4);
    }
}

#[test]
fn takes_the_timer_interrupt() {
    let mut machine = Machine::new(&[NOP, NOP, NOP, NOP]);
    machine.cpu.cop0.write(COMPARE, 1);
    machine.cpu.cop0.set(STATUS, STATUS_IE | CAUSE_TIMER);
    let machine = machine.run(2);

    assert_eq!(machine.cause_code(), 0);
    assert_ne!(machine.cpu.cop0.read(CAUSE) & CAUSE_TIMER, 0);
    assert_eq!(machine.cpu.pc(), VECTOR);
    assert_eq!(machine.cpu.cop0.read(EPC), 0xFFFF_FFFF_8000_1004);
}

#[test]
fn reports_coprocessor_unusable_codes() {
    let mut cpu = Cpu::boot(PROGRAM);

    cpu.raise(Exception::CoprocessorUnusable(1).into(), cpu.pc(), false);

    assert_eq!((cpu.cop0.read(CAUSE) >> 28) & 3, 1);
    assert_eq!((cpu.cop0.read(CAUSE) >> 2) & 0x1F, 11);
}

#[test]
fn takes_the_rcp_interrupt_while_it_is_raised() {
    let mut machine = Machine::new(&[NOP, NOP]);
    machine.cpu.cop0.set(STATUS, STATUS_IE | CAUSE_RCP);

    machine.cpu.set_rcp_interrupt(true);
    assert_ne!(machine.cpu.cop0.read(CAUSE) & CAUSE_RCP, 0);
    machine.cpu.set_rcp_interrupt(false);
    let machine = machine.run(1);
    assert_eq!(machine.cpu.pc(), 0xFFFF_FFFF_8000_1004);

    let mut machine = machine;
    machine.cpu.set_rcp_interrupt(true);
    let machine = machine.run(1);
    assert_eq!(machine.cause_code(), 0);
    assert_eq!(machine.cpu.pc(), VECTOR);
}
