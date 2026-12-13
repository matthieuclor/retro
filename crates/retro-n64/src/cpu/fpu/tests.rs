use super::super::{
    cop0::{STATUS, STATUS_COP1, STATUS_FULL_FLOAT},
    tests::{DATA, Machine, VECTOR, immediate},
};

const SINGLE: u32 = 0x10;
const DOUBLE: u32 = 0x11;
const WORD: u32 = 0x14;
const LONG: u32 = 0x15;
const ORI: u32 = 0x0D;

fn cop1(operation: u32, rt: u32, fs: u32) -> u32 {
    (0x11 << 26) | (operation << 21) | (rt << 16) | (fs << 11)
}

fn operation(format: u32, funct: u32) -> u32 {
    cop1(format, 2, 1) | (3 << 6) | funct
}

fn single(value: f32) -> u64 {
    u64::from(value.to_bits())
}

fn double(value: f64) -> u64 {
    value.to_bits()
}

fn machine(program: &[u32], half: bool) -> Machine {
    let mut machine = Machine::new(program);
    if half {
        let status = machine.cpu.cop0.read(STATUS);
        machine.cpu.cop0.set(STATUS, status & !STATUS_FULL_FLOAT);
    }
    machine
}

fn calculate(instruction: u32, a: u64, b: u64, control: u32) -> Machine {
    let mut machine = machine(&[instruction], false);
    machine.cpu.fpu.write64(1, a, true);
    machine.cpu.fpu.write64(2, b, true);
    machine.cpu.fpu.write64(3, 0xDEAD, true);
    machine.cpu.fpu.write_control(control);
    machine.run(1)
}

fn result(machine: &Machine) -> u64 {
    machine.cpu.fpu.read64(3, true)
}

#[test]
fn moves_full_registers() {
    let machine = machine(
        &[
            cop1(0x04, 1, 5),
            cop1(0x00, 3, 5),
            cop1(0x05, 2, 6),
            cop1(0x01, 4, 6),
        ],
        false,
    )
    .with(&[(1, 0x8000_0001), (2, 0x1122_3344_5566_7788)])
    .run(4);

    assert_eq!(machine.cpu.fpu.read64(5, true), 0x8000_0001);
    assert_eq!(machine.cpu.gpr(3), 0xFFFF_FFFF_8000_0001);
    assert_eq!(machine.cpu.gpr(4), 0x1122_3344_5566_7788);
}

#[test]
fn pairs_registers_in_half_mode() {
    let machine = machine(
        &[
            cop1(0x04, 1, 5),
            cop1(0x04, 2, 4),
            cop1(0x01, 3, 5),
            cop1(0x05, 3, 7),
            cop1(0x00, 4, 7),
            cop1(0x00, 5, 6),
        ],
        true,
    )
    .with(&[(1, 0x1111_2222), (2, 0x3333_4444)])
    .run(6);

    assert_eq!(machine.cpu.gpr(3), 0x1111_2222_3333_4444);
    assert_eq!(machine.cpu.fpu.read64(6, true), 0x1111_2222_3333_4444);
    assert_eq!(machine.cpu.gpr(4), 0x1111_2222);
    assert_eq!(machine.cpu.gpr(5), 0x3333_4444);
}

#[test]
fn moves_control_registers() {
    let machine = machine(
        &[
            cop1(0x06, 1, 31),
            cop1(0x06, 1, 5),
            cop1(0x02, 3, 0),
            cop1(0x02, 4, 31),
            cop1(0x02, 5, 5),
        ],
        false,
    )
    .with(&[(1, 0xFF80_0F83), (5, 9)])
    .run(5);

    assert_eq!(machine.cpu.gpr(3), 0x0A00);
    assert_eq!(machine.cpu.gpr(4), 0x0180_0F83);
    assert_eq!(machine.cpu.gpr(5), 0);
}

#[test]
fn traps_when_the_control_write_raises_an_enabled_cause() {
    for value in [(1 << 12) | (1 << 7), 1 << 17] {
        let machine = machine(&[cop1(0x06, 1, 31)], false)
            .with(&[(1, value)])
            .run(1);

        assert_eq!(machine.cause_code(), 15);
        assert_eq!(machine.cpu.pc(), VECTOR);
    }
}

#[test]
fn branches_on_the_condition() {
    for (condition, rt, expected) in [
        (false, 0, 0x1010),
        (false, 1, 0x1008),
        (false, 2, 0x1010),
        (false, 3, 0x100C),
        (true, 1, 0x1010),
        (true, 0, 0x1008),
        (true, 3, 0x1010),
        (true, 2, 0x100C),
    ] {
        let mut machine = machine(&[cop1(0x08, rt, 0) | 3, immediate(ORI, 0, 5, 7)], false);
        machine.cpu.fpu.set_condition(condition);
        let machine = machine.run(2);

        assert_eq!(
            machine.cpu.pc(),
            0xFFFF_FFFF_8000_0000 | expected,
            "{condition} {rt}"
        );
    }
}

#[test]
fn computes_single_operations() {
    for (funct, expected) in [
        (0x00, single(3.75)),
        (0x01, single(0.75)),
        (0x02, single(3.375)),
        (0x03, single(1.5)),
        (0x04, single(1.5)),
        (0x05, single(2.25)),
        (0x06, single(2.25)),
        (0x07, single(-2.25)),
        (0x08, 2),
        (0x09, 2),
        (0x0A, 3),
        (0x0B, 2),
        (0x0C, 2),
        (0x0D, 2),
        (0x0E, 3),
        (0x0F, 2),
        (0x21, double(2.25)),
        (0x24, 2),
        (0x25, 2),
    ] {
        let machine = calculate(operation(SINGLE, funct), single(2.25), single(1.5), 0);

        assert_eq!(result(&machine), expected, "{funct:02X}");
    }
}

#[test]
fn computes_double_operations() {
    for (funct, expected) in [
        (0x00, double(3.75)),
        (0x01, double(0.75)),
        (0x02, double(3.375)),
        (0x03, double(1.5)),
        (0x04, double(1.5)),
        (0x05, double(2.25)),
        (0x06, double(2.25)),
        (0x07, double(-2.25)),
        (0x20, single(2.25)),
        (0x24, 2),
        (0x25, 2),
    ] {
        let machine = calculate(operation(DOUBLE, funct), double(2.25), double(1.5), 0);

        assert_eq!(result(&machine), expected, "{funct:02X}");
    }
}

#[test]
fn converts_integers() {
    for (format, funct, value, expected) in [
        (WORD, 0x20, 0xFFFF_FFFB, single(-5.0)),
        (WORD, 0x21, 0xFFFF_FFFB, double(-5.0)),
        (LONG, 0x20, (-5_i64) as u64, single(-5.0)),
        (LONG, 0x21, (-5_i64) as u64, double(-5.0)),
    ] {
        let machine = calculate(operation(format, funct), value, 0, 0);

        assert_eq!(result(&machine), expected, "{format:02X} {funct:02X}");
    }
}

#[test]
fn rounds_with_the_control_mode() {
    let machine = calculate(operation(SINGLE, 0x24), single(2.5), 0, 2);

    assert_eq!(result(&machine), 3);
    assert_eq!(machine.cpu.fpu.control() >> 12 & 0x3F, 1);
    assert_eq!(machine.cpu.fpu.control() >> 2 & 0x1F, 1);
}

#[test]
fn flushes_denormal_results_when_enabled() {
    let tiny = single(f32::MIN_POSITIVE);
    let flushed = calculate(operation(SINGLE, 0x03), tiny, single(2.0), 1 << 24);
    let trapped = calculate(operation(SINGLE, 0x03), tiny, single(2.0), 0);

    assert_eq!(result(&flushed), 0);
    assert_eq!(trapped.cause_code(), 15);
    assert_eq!(result(&trapped), 0xDEAD);
}

#[test]
fn computes_in_half_mode() {
    let mut machine = machine(
        &[
            cop1(DOUBLE, 4, 2) | (6 << 6),
            cop1(SINGLE, 9, 9) | (11 << 6),
        ],
        true,
    );
    machine.cpu.fpu.write64(2, double(1.5), false);
    machine.cpu.fpu.write64(4, double(2.0), false);
    machine.cpu.fpu.write32(9, single(0.25) as u32, false);
    let machine = machine.run(2);

    assert_eq!(machine.cpu.fpu.read64(6, false), double(3.5));
    assert_eq!(machine.cpu.fpu.read32(11, false), single(0.5) as u32);
}

#[test]
fn traps_unimplemented_operations() {
    for (format, funct) in [(SINGLE, 0x20), (DOUBLE, 0x21), (SINGLE, 0x10), (WORD, 0x00)] {
        let machine = calculate(operation(format, funct), single(1.0), single(1.0), 0);

        assert_eq!(machine.cause_code(), 15, "{format:02X} {funct:02X}");
        assert_eq!(result(&machine), 0xDEAD);
        assert_ne!(machine.cpu.fpu.control() & (1 << 17), 0);
    }
}

#[test]
fn traps_enabled_exceptions_and_records_disabled_ones() {
    let trapped = calculate(operation(SINGLE, 0x03), single(1.0), 0, 1 << 10);
    let recorded = calculate(operation(SINGLE, 0x03), single(1.0), 0, 0);

    assert_eq!(trapped.cause_code(), 15);
    assert_eq!(result(&trapped), 0xDEAD);
    assert_eq!(result(&recorded), single(f32::INFINITY));
    assert_eq!(recorded.cpu.fpu.control() & 0x3_F07C, (1 << 15) | (1 << 5));
}

#[test]
fn compares_values() {
    let nan = u64::from(0x7FBF_FFFF_u32);
    let signaling = u64::from(0x7FC0_0000_u32);
    for (funct, a, b, control, condition, code) in [
        (0x3C, single(1.0), single(2.0), 0, true, 0),
        (0x32, single(1.0), single(2.0), 1 << 23, false, 0),
        (0x31, nan, single(2.0), 0, true, 0),
        (0x38, nan, single(2.0), 1 << 23, false, 0),
        (0x38, nan, single(2.0), 1 << 11, false, 15),
        (0x30, signaling, single(2.0), 1 << 23, true, 15),
        (
            0x32,
            u64::from(0x801E_FE04_u32),
            single(0.0),
            1 << 11,
            false,
            0,
        ),
        (
            0x3C,
            u64::from(0x801E_FE04_u32),
            single(0.0),
            1 << 11,
            true,
            0,
        ),
        (0x32, u64::from(0x8000_0000_u32), single(0.0), 0, true, 0),
    ] {
        let machine = calculate(operation(SINGLE, funct), a, b, control);

        assert_eq!(machine.cpu.fpu.condition(), condition, "{funct:02X}");
        assert_eq!(machine.cause_code(), code, "{funct:02X}");
    }
    let doubles = calculate(operation(DOUBLE, 0x32), double(2.0), double(2.0), 0);
    assert!(doubles.cpu.fpu.condition());
}

#[test]
fn rejects_reserved_formats_and_operations() {
    for instruction in [cop1(0x03, 0, 0), cop1(0x12, 0, 0)] {
        let machine = machine(&[instruction], false).run(1);

        assert_eq!(machine.cause_code(), 10, "{instruction:08X}");
    }
}

#[test]
fn loads_and_stores_floats() {
    let mut machine = machine(
        &[
            immediate(0x35, 1, 2, 0),
            immediate(0x31, 1, 3, 4),
            immediate(0x3D, 1, 2, 8),
            immediate(0x39, 1, 3, 16),
        ],
        false,
    )
    .with(&[(1, DATA)]);
    machine.bus.write_u64(0x2000, 0x1122_3344_5566_7788);
    let machine = machine.run(4);

    assert_eq!(machine.cpu.fpu.read64(2, true), 0x1122_3344_5566_7788);
    assert_eq!(machine.cpu.fpu.read32(3, true), 0x5566_7788);
    assert_eq!(machine.bus.read_u64(0x2008), 0x1122_3344_5566_7788);
    assert_eq!(machine.bus.read_u32(0x2010), 0x5566_7788);
}

#[test]
fn loads_and_stores_pairs_in_half_mode() {
    let mut machine = machine(
        &[
            immediate(0x35, 1, 3, 0),
            immediate(0x31, 1, 5, 4),
            immediate(0x39, 1, 3, 8),
        ],
        true,
    )
    .with(&[(1, DATA)]);
    machine.bus.write_u64(0x2000, 0x1122_3344_5566_7788);
    let machine = machine.run(3);

    assert_eq!(machine.cpu.fpu.read64(2, false), 0x1122_3344_5566_7788);
    assert_eq!(machine.cpu.fpu.read64(4, false), 0x5566_7788_0000_0000);
    assert_eq!(machine.bus.read_u32(0x2008), 0x1122_3344);
}

#[test]
fn raises_address_errors_on_misaligned_accesses() {
    for (instruction, code) in [
        (immediate(0x31, 1, 2, 2), 4),
        (immediate(0x35, 1, 2, 4), 4),
        (immediate(0x39, 1, 2, 2), 5),
        (immediate(0x3D, 1, 2, 4), 5),
    ] {
        let machine = machine(&[instruction], false).with(&[(1, DATA)]).run(1);

        assert_eq!(machine.cause_code(), code, "{instruction:08X}");
    }
}

#[test]
fn requires_the_coprocessor_to_be_usable() {
    for instruction in [
        cop1(0x00, 1, 1),
        immediate(0x31, 1, 2, 0),
        immediate(0x39, 1, 2, 0),
    ] {
        let mut machine = machine(&[instruction], false).with(&[(1, DATA)]);
        let status = machine.cpu.cop0.read(STATUS);
        machine.cpu.cop0.set(STATUS, status & !STATUS_COP1);
        let machine = machine.run(1);

        assert_eq!(machine.cause_code(), 11, "{instruction:08X}");
        assert_eq!(
            machine.cpu.cop0.read(super::super::cop0::CAUSE) >> 28 & 3,
            1
        );
    }
}
