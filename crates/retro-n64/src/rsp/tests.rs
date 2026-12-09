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
fn stops_on_vector_computational_instructions() {
    for instruction in [0x4A00_0000, 0x4B20_0000] {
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

fn lwc2(kind: u32, base: u32, vt: u32, element: u32, offset: u32) -> u32 {
    (0x32 << 26) | (base << 21) | (vt << 16) | (kind << 11) | (element << 7) | (offset & 0x7F)
}

fn swc2(kind: u32, base: u32, vt: u32, element: u32, offset: u32) -> u32 {
    (0x3A << 26) | (base << 21) | (vt << 16) | (kind << 11) | (element << 7) | (offset & 0x7F)
}

fn cop2(rs: u32, rt: u32, rd: u32, element: u32) -> u32 {
    (0x12 << 26) | (rs << 21) | (rt << 16) | (rd << 11) | (element << 7)
}

fn patterned(program: &[u32]) -> (Rsp, Bus) {
    let (mut rsp, mut bus) = machine(program, 0);
    for address in 0..0x1000 {
        bus.write_u8(DMEM + address, address as u8);
    }
    bus.write_u32(SP_STATUS, 1);
    run(&mut rsp, &mut bus, program.len());
    (rsp, bus)
}

fn dmem(bus: &Bus, address: u32, length: u32) -> Vec<u8> {
    (address..address + length)
        .map(|address| bus.read_u8(DMEM + address))
        .collect()
}

#[test]
fn moves_between_scalar_and_vector_registers() {
    let program = [
        i(0x0D, 0, 1, 0x1234),
        i(0x0D, 0, 5, 0x8001),
        cop2(4, 1, 2, 0),
        cop2(4, 1, 2, 15),
        cop2(4, 1, 2, 3),
        cop2(0, 3, 2, 15),
        cop2(0, 4, 2, 4),
        cop2(4, 5, 3, 0),
        cop2(0, 6, 3, 0),
        cop2(6, 5, 0, 0),
        cop2(2, 7, 0, 0),
        cop2(6, 1, 1, 0),
        cop2(2, 8, 1, 0),
        cop2(6, 5, 2, 0),
        cop2(2, 9, 3, 0),
        cop2(1, 10, 0, 0),
    ];
    let (rsp, _) = machine_run(&program);

    assert_eq!(
        rsp.vpr(2),
        Vector([0x1234, 0x0012, 0x3400, 0, 0, 0, 0, 0x0012])
    );
    assert_eq!(rsp.gpr(3), 0x1212);
    assert_eq!(rsp.gpr(4), 0x3400);
    assert_eq!(rsp.gpr(6), 0xFFFF_8001);
    assert_eq!(rsp.gpr(7), 0xFFFF_8001);
    assert_eq!(rsp.gpr(8), 0x1234);
    assert_eq!(rsp.gpr(9), 1);
    assert_eq!(rsp.gpr(10), 0);
}

fn machine_run(program: &[u32]) -> (Rsp, Bus) {
    let (mut rsp, mut bus) = machine(program, 1);
    run(&mut rsp, &mut bus, program.len());
    (rsp, bus)
}

#[test]
fn loads_vectors_in_every_layout() {
    let program = [
        i(0x0D, 0, 1, 0x100),
        i(0x0D, 0, 2, 0x10C),
        i(0x0D, 0, 3, 0x103),
        i(0x0D, 0, 4, 0x108),
        lwc2(0, 1, 1, 3, 1),
        lwc2(1, 1, 2, 15, 1),
        lwc2(2, 1, 3, 0, 0x7F),
        lwc2(3, 1, 4, 8, 0),
        lwc2(4, 2, 5, 0, 0),
        lwc2(4, 1, 6, 14, 0),
        lwc2(5, 2, 7, 0, 0),
        lwc2(6, 3, 8, 0, 0),
        lwc2(7, 3, 9, 1, 0),
        lwc2(8, 3, 10, 0, 0),
        lwc2(9, 3, 11, 0, 0),
        lwc2(9, 3, 12, 12, 0),
        lwc2(10, 1, 13, 0, 0),
        lwc2(12, 1, 14, 0, 0),
        lwc2(11, 4, 16, 2, 0),
    ];
    let (rsp, _) = patterned(&program);

    let expected = [
        (1, [0, 0x0001, 0, 0, 0, 0, 0, 0]),
        (2, [0, 0, 0, 0, 0, 0, 0, 0x0002]),
        (3, [0xFCFD, 0xFEFF, 0, 0, 0, 0, 0, 0]),
        (4, [0, 0, 0, 0, 0x0001, 0x0203, 0x0405, 0x0607]),
        (5, [0x0C0D, 0x0E0F, 0, 0, 0, 0, 0, 0]),
        (6, [0, 0, 0, 0, 0, 0, 0, 0x0001]),
        (7, [0, 0, 0x0001, 0x0203, 0x0405, 0x0607, 0x0809, 0x0A0B]),
        (8, [0x300, 0x400, 0x500, 0x600, 0x700, 0x800, 0x900, 0xA00]),
        (9, [0x100, 0x180, 0x200, 0x280, 0x300, 0x380, 0x400, 0x480]),
        (10, [0x180, 0x280, 0x380, 0x480, 0x580, 0x680, 0x780, 0x080]),
        (11, [0x180, 0x380, 0x580, 0x780, 0, 0, 0, 0]),
        (12, [0, 0, 0, 0, 0, 0, 0x380, 0x580]),
        (13, [0; 8]),
        (14, [0; 8]),
    ];
    for (register, lanes) in expected {
        assert_eq!(rsp.vpr(register), Vector(lanes), "v{register}");
    }
    let transposed = [
        0x1011, 0x1213, 0x1415, 0x1617, 0x0809, 0x0A0B, 0x0C0D, 0x0E0F,
    ];
    for (offset, value) in transposed.into_iter().enumerate() {
        let lane = (offset + 7) % 8;
        assert_eq!(rsp.vpr(16 + offset).0[lane], value, "v{}", 16 + offset);
    }
}

#[test]
fn stores_vectors_in_every_layout() {
    let mut program = vec![i(0x0D, 0, 6, 0x2F0), lwc2(4, 6, 1, 0, 0)];
    program.extend((8..16).map(|register| lwc2(4, 6, register, 0, 0)));
    program.extend([
        i(0x0D, 0, 1, 0x800),
        i(0x0D, 0, 2, 0x80C),
        i(0x0D, 0, 3, 0x804),
        i(0x0D, 0, 4, 0x803),
        i(0x0D, 0, 5, 0x802),
        swc2(0, 1, 1, 3, 0),
        swc2(1, 1, 1, 15, 8),
        swc2(2, 1, 1, 0, 8),
        swc2(3, 1, 1, 8, 6),
        swc2(4, 2, 1, 0, 4),
        swc2(5, 3, 1, 0, 6),
        swc2(6, 1, 1, 0, 14),
        swc2(6, 1, 1, 8, 15),
        swc2(7, 1, 1, 0, 16),
        swc2(7, 1, 1, 8, 17),
        swc2(8, 4, 1, 0, 9),
        swc2(9, 4, 1, 0, 10),
        swc2(9, 1, 1, 2, 11),
        swc2(10, 5, 1, 1, 12),
        swc2(11, 4, 8, 2, 13),
        swc2(12, 1, 1, 0, 0),
    ]);
    let (_, bus) = patterned(&program);

    let packed: Vec<u8> = (0..8).map(|lane| 0xF0 + lane * 2).collect();
    let shifted: Vec<u8> = (0..8).map(|lane| 0xE1 + lane * 4).collect();
    assert_eq!(dmem(&bus, 0x800, 2), [0xF3, 0x01]);
    assert_eq!(dmem(&bus, 0x810, 3), [0xFF, 0xF0, 0x12]);
    assert_eq!(dmem(&bus, 0x820, 5), [0xF0, 0xF1, 0xF2, 0xF3, 0x24]);
    assert_eq!(dmem(&bus, 0x830, 8), (0xF8..=0xFF).collect::<Vec<u8>>());
    assert_eq!(dmem(&bus, 0x84C, 5), [0xF0, 0xF1, 0xF2, 0xF3, 0x50]);
    assert_eq!(dmem(&bus, 0x860, 6), [0xFC, 0xFD, 0xFE, 0xFF, 0x64, 0x65]);
    assert_eq!(dmem(&bus, 0x870, 8), packed);
    assert_eq!(dmem(&bus, 0x878, 8), shifted);
    assert_eq!(dmem(&bus, 0x880, 8), shifted);
    assert_eq!(dmem(&bus, 0x888, 8), packed);
    assert_eq!(
        dmem(&bus, 0x890, 16),
        [
            0x90, 0xFD, 0x92, 0xE1, 0x94, 0xE5, 0x96, 0xE9, 0x98, 0xED, 0x9A, 0xF1, 0x9C, 0xF5,
            0x9E, 0xF9
        ]
    );
    assert_eq!(
        dmem(&bus, 0x8A0, 16),
        [
            0xA0, 0xA1, 0xA2, 0xE1, 0xA4, 0xA5, 0xA6, 0xE5, 0xA8, 0xA9, 0xAA, 0xE9, 0xAC, 0xAD,
            0xAE, 0xED
        ]
    );
    assert_eq!(
        dmem(&bus, 0x8B0, 16),
        [
            0, 0xB1, 0xB2, 0xB3, 0, 0xB5, 0xB6, 0xB7, 0, 0xB9, 0xBA, 0xBB, 0, 0xBD, 0xBE, 0xBF
        ]
    );
    let rotated = |shift: u8| -> Vec<u8> { (0..16).map(|j| 0xF0 + ((j + shift) & 15)).collect() };
    assert_eq!(dmem(&bus, 0x8C0, 16), rotated(15));
    assert_eq!(dmem(&bus, 0x8D0, 16), rotated(13));
}
