use super::*;
use crate::{Interface, RamSize, bus::tests::test_rom};

const NOP: u32 = 0;
const BREAK: u32 = 0x0000_000D;
const IMEM: u32 = 0x0400_1000;
const DMEM: u32 = 0x0400_0000;
const SP_STATUS: u32 = 0x0404_0010;

fn r(funct: u32, rs: u32, rt: u32, rd: u32, sa: u32) -> u32 {
    (rs << 21) | (rt << 16) | (rd << 11) | (sa << 6) | funct
}

fn i(opcode: u32, rs: u32, rt: u32, immediate: u32) -> u32 {
    (opcode << 26) | (rs << 21) | (rt << 16) | (immediate & 0xFFFF)
}

fn mfc0(rt: u32, rd: u32) -> u32 {
    0x4000_0000 | (rt << 16) | (rd << 11)
}

fn mtc0(rt: u32, rd: u32) -> u32 {
    0x4080_0000 | (rt << 16) | (rd << 11)
}

fn machine(program: &[u32], status: u32) -> (Rsp, Bus) {
    let mut bus = Bus::new(&test_rom(), RamSize::Base);
    for (index, word) in program.iter().enumerate() {
        bus.write_u32(IMEM + index as u32 * 4, *word);
    }
    bus.write_u32(SP_STATUS, status);
    (Rsp::default(), bus)
}

fn run(rsp: &mut Rsp, bus: &mut Bus, steps: usize) {
    for _ in 0..steps {
        rsp.step(bus).unwrap();
    }
}

#[test]
fn does_nothing_while_halted() {
    let (mut rsp, mut bus) = machine(&[i(0x0D, 0, 1, 5)], 0);

    run(&mut rsp, &mut bus, 3);

    assert_eq!(rsp.gpr(1), 0);
    assert_eq!(bus.rsp_pc(), (0, 4));
}

#[test]
fn computes_without_overflow_exceptions() {
    let program = [
        i(0x0D, 0, 1, 5),
        i(0x0F, 0, 2, 0x8000),
        i(0x08, 2, 3, 0xFFFF),
        i(0x09, 1, 4, 0xFFFE),
        r(0x20, 3, 1, 5, 0),
        r(0x21, 1, 4, 6, 0),
        r(0x22, 1, 4, 7, 0),
        r(0x23, 4, 1, 8, 0),
        r(0x24, 1, 4, 9, 0),
        r(0x25, 1, 4, 10, 0),
        r(0x26, 1, 4, 11, 0),
        r(0x27, 1, 4, 12, 0),
        r(0x2A, 2, 1, 13, 0),
        r(0x2B, 2, 1, 14, 0),
        i(0x0A, 2, 15, 0),
        i(0x0B, 1, 16, 0xFFFF),
        i(0x0C, 1, 17, 4),
        i(0x0E, 1, 18, 0xF),
        r(0x00, 0, 1, 19, 4),
        r(0x02, 0, 2, 20, 4),
        r(0x03, 0, 2, 21, 4),
        r(0x04, 4, 1, 22, 0),
        r(0x06, 4, 2, 23, 0),
        r(0x07, 4, 2, 24, 0),
        i(0x0D, 0, 0, 7),
        r(0x3F, 1, 1, 25, 0),
        i(0x3F, 1, 26, 0),
        0x4020_0000,
    ];
    let (mut rsp, mut bus) = machine(&program, 1);

    run(&mut rsp, &mut bus, program.len());

    let expected = [
        (1, 5),
        (2, 0x8000_0000),
        (3, 0x7FFF_FFFF),
        (4, 3),
        (5, 0x8000_0004),
        (6, 8),
        (7, 2),
        (8, 0xFFFF_FFFE),
        (9, 1),
        (10, 7),
        (11, 6),
        (12, 0xFFFF_FFF8),
        (13, 1),
        (14, 0),
        (15, 1),
        (16, 1),
        (17, 4),
        (18, 0xA),
        (19, 0x50),
        (20, 0x0800_0000),
        (21, 0xF800_0000),
        (22, 40),
        (23, 0x1000_0000),
        (24, 0xF000_0000),
        (0, 0),
        (25, 0),
        (26, 0),
    ];
    for (register, value) in expected {
        assert_eq!(rsp.gpr(register), value, "r{register}");
    }
}

#[test]
fn follows_branches_and_jumps_after_their_delay_slot() {
    let mut program = [NOP; 30];
    program[0] = i(0x0D, 0, 1, 1);
    program[1] = i(0x04, 1, 1, 2);
    program[2] = i(0x0D, 0, 2, 2);
    program[3] = i(0x0D, 0, 3, 3);
    program[4] = i(0x05, 1, 0, 2);
    program[6] = i(0x0D, 0, 4, 4);
    program[7] = i(0x06, 0, 0, 1);
    program[9] = i(0x07, 1, 0, 1);
    program[11] = i(0x01, 0, 0x10, 1);
    program[13] = i(0x01, 0, 0x11, 1);
    program[15] = 0x0C00_0000 | 20;
    program[20] = i(0x0D, 0, 5, 0x60);
    program[21] = r(0x08, 5, 0, 0, 0);
    program[24] = i(0x0D, 0, 6, 0x74);
    program[25] = r(0x09, 6, 0, 7, 0);
    program[29] = 0x0800_0000;
    let (mut rsp, mut bus) = machine(&program, 1);

    run(&mut rsp, &mut bus, 22);

    assert_eq!(bus.rsp_pc(), (0x78, 0));
    assert_eq!(rsp.gpr(2), 2);
    assert_eq!(rsp.gpr(3), 0);
    assert_eq!(rsp.gpr(4), 0);
    assert_eq!(rsp.gpr(31), 0x44);
    assert_eq!(rsp.gpr(7), 0x6C);
}

#[test]
fn links_even_when_a_regimm_branch_is_not_taken() {
    let (mut rsp, mut bus) = machine(&[i(0x01, 0, 0, 4), i(0x01, 0, 0x10, 4)], 1);

    run(&mut rsp, &mut bus, 1);

    assert_eq!(rsp.gpr(31), 0);

    run(&mut rsp, &mut bus, 2);

    assert_eq!(rsp.gpr(31), 0xC);
    assert_eq!(bus.rsp_pc(), (0xC, 0x10));
}

#[test]
fn loads_and_stores_misaligned_data_wrapping_around_dmem() {
    let program = [
        i(0x0F, 0, 2, 0x8899),
        i(0x0D, 2, 2, 0xAABB),
        i(0x0D, 0, 1, 0xFFE),
        i(0x2B, 1, 2, 0),
        i(0x23, 1, 3, 0),
        i(0x20, 1, 4, 0),
        i(0x24, 1, 5, 0),
        i(0x21, 1, 6, 1),
        i(0x25, 1, 7, 1),
        i(0x27, 1, 8, 0),
        i(0x29, 0, 2, 0x10),
        i(0x28, 0, 2, 0x13),
    ];
    let (mut rsp, mut bus) = machine(&program, 1);

    run(&mut rsp, &mut bus, program.len());

    assert_eq!(bus.read_u32(DMEM), 0xAABB_0000);
    assert_eq!(bus.read_u32(DMEM + 0xFFC), 0x0000_8899);
    assert_eq!(bus.read_u32(DMEM + 0x10), 0xAABB_00BB);
    assert_eq!(rsp.gpr(3), 0x8899_AABB);
    assert_eq!(rsp.gpr(4), 0xFFFF_FF88);
    assert_eq!(rsp.gpr(5), 0x88);
    assert_eq!(rsp.gpr(6), 0xFFFF_99AA);
    assert_eq!(rsp.gpr(7), 0x99AA);
    assert_eq!(rsp.gpr(8), 0x8899_AABB);
}

#[test]
fn reaches_sp_and_dp_registers_through_cop0() {
    let program = [
        i(0x0D, 0, 1, 1),
        mtc0(1, 7),
        mfc0(2, 7),
        mfc0(3, 4),
        i(0x0D, 0, 4, 0x55),
        mtc0(4, 9),
        mfc0(5, 9),
    ];
    let (mut rsp, mut bus) = machine(&program, 1);

    run(&mut rsp, &mut bus, program.len());

    assert_eq!(rsp.gpr(2), 1);
    assert_eq!(rsp.gpr(3), 0);
    assert_eq!(bus.register(Interface::Dp, 1), 0x55);
    assert_eq!(rsp.gpr(5), 0x55);
}

#[test]
fn breaks_into_a_halt_and_interrupts_the_cpu() {
    let (mut rsp, mut bus) = machine(&[BREAK, i(0x0D, 0, 1, 1)], 1 | 1 << 8);

    run(&mut rsp, &mut bus, 3);

    assert_eq!(bus.read_u32(SP_STATUS) & 0b11, 0b11);
    assert_eq!(bus.register(Interface::Mi, 2), 1);
    assert_eq!(rsp.gpr(1), 0);
}

#[test]
fn stops_on_vector_unit_instructions() {
    for instruction in [0x4A00_0000, 0xC800_0000, 0xE800_0000] {
        let (mut rsp, mut bus) = machine(&[NOP, instruction], 1);
        rsp.step(&mut bus).unwrap();

        let stop = rsp.step(&mut bus).unwrap_err();

        assert_eq!(
            stop,
            Unimplemented {
                processor: Processor::Rsp,
                pc: 4,
                instruction: Instruction(instruction),
            }
        );
    }
}
