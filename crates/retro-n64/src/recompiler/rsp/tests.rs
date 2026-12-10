use crate::{
    Bus, RamSize, Recompiler, Rsp,
    bus::tests::test_rom,
    recompiler::tests::{Counters, Interpreter},
    rsp::Snapshot,
};

const IMEM: u32 = 0x0400_1000;
const SP_STATUS: u32 = 0x0404_0010;
const NOP: u32 = 0;
const BREAK: u32 = 0x0000_000D;
const COUNTER: u32 = 30;
const EDGES: [u8; 16] = [
    0x80, 0x00, 0x7F, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x01, 0xFF, 0xFE, 0x12, 0x34, 0x80, 0x01,
];
const LQV: u32 = 4;
const SPECIAL_ADDU: u32 = 0x21;

struct Machine {
    rsp: Rsp,
    bus: Bus,
}

type State = (Snapshot, Vec<u8>, u32);

impl Machine {
    fn new(program: &[u32]) -> Self {
        let mut bus = Bus::new(&test_rom(), RamSize::Base);
        for (index, &word) in program.iter().enumerate() {
            bus.write_u32(IMEM + 4 * index as u32, word);
        }
        for (offset, byte) in bus.dmem_mut().iter_mut().enumerate() {
            *byte = pattern(offset);
        }
        bus.set_rsp_pcs(0, 4);
        Self {
            rsp: Rsp::default(),
            bus,
        }
    }

    fn state(&self) -> State {
        (
            self.rsp.snapshot(&self.bus),
            self.bus.dmem().to_vec(),
            self.bus.read_u32(SP_STATUS),
        )
    }
}

fn pattern(offset: usize) -> u8 {
    if offset < 0x200 {
        EDGES[offset % EDGES.len()] ^ (offset / 16) as u8
    } else {
        (offset.wrapping_mul(0x9E37_79B9) >> 13) as u8
    }
}

fn recompiler() -> (Recompiler, Counters) {
    let counters = Counters::default();
    let recompiler = Recompiler::new(Box::new(Interpreter::new(counters.clone())));
    (recompiler, counters)
}

fn compare(program: &[u32], steps: u64, lead: bool) -> Counters {
    let (mut recompiler, counters) = recompiler();
    compare_with(&mut recompiler, program, steps, lead);
    counters
}

fn compare_with(recompiler: &mut Recompiler, program: &[u32], steps: u64, lead: bool) {
    let mut interpreted = Machine::new(program);
    let mut compiled = Machine::new(program);
    if lead {
        interpreted.bus.dmem_mut().record();
        compiled.bus.dmem_mut().record();
    }
    let expected = interpreted
        .rsp
        .interpret(&mut interpreted.bus, steps, lead)
        .0;
    let executed = recompiler.run_rsp(&mut compiled.rsp, &mut compiled.bus, steps, lead);
    assert_eq!(executed, expected);
    assert_eq!(compiled.state(), interpreted.state());
    if lead {
        interpreted.bus.dmem_mut().rewind();
        compiled.bus.dmem_mut().rewind();
        assert_eq!(
            compiled.bus.dmem().to_vec(),
            interpreted.bus.dmem().to_vec()
        );
        assert_eq!(
            compiled.bus.dmem().to_vec(),
            Machine::new(&[]).bus.dmem().to_vec()
        );
    }
}

fn special(funct: u32, rd: u32, rs: u32, rt: u32) -> u32 {
    (rs << 21) | (rt << 16) | (rd << 11) | funct
}

fn shift(funct: u32, rd: u32, rt: u32, sa: u32) -> u32 {
    (rt << 16) | (rd << 11) | (sa << 6) | funct
}

fn immediate(opcode: u32, rt: u32, rs: u32, value: i32) -> u32 {
    (opcode << 26) | (rs << 21) | (rt << 16) | (value as u32 & 0xFFFF)
}

fn branch(opcode: u32, rs: u32, rt: u32, from: usize, to: usize) -> u32 {
    immediate(opcode, rt, rs, to as i32 - from as i32 - 1)
}

fn regimm(kind: u32, rs: u32, from: usize, to: usize) -> u32 {
    branch(0x01, rs, kind, from, to)
}

fn jump(opcode: u32, index: usize) -> u32 {
    (opcode << 26) | index as u32
}

fn cop0(rs: u32, rt: u32, rd: u32) -> u32 {
    (0x10 << 26) | (rs << 21) | (rt << 16) | (rd << 11)
}

fn cop2(rs: u32, rt: u32, rd: u32, element: u32) -> u32 {
    (0x12 << 26) | (rs << 21) | (rt << 16) | (rd << 11) | (element << 7)
}

fn compute(funct: u32, vd: u32, vs: u32, vt: u32, element: u32) -> u32 {
    0x4A00_0000 | (element << 21) | (vt << 16) | (vs << 11) | (vd << 6) | funct
}

fn memory(opcode: u32, kind: u32, vt: u32, base: u32, element: u32, offset: i32) -> u32 {
    (opcode << 26)
        | (base << 21)
        | (vt << 16)
        | (kind << 11)
        | (element << 7)
        | (offset as u32 & 0x7F)
}

fn load_vector(kind: u32, vt: u32, base: u32, element: u32, offset: i32) -> u32 {
    memory(0x32, kind, vt, base, element, offset)
}

fn store_vector(kind: u32, vt: u32, base: u32, element: u32, offset: i32) -> u32 {
    memory(0x3A, kind, vt, base, element, offset)
}

fn looped(setup: &[u32], body: &[u32], iterations: i32) -> Vec<u32> {
    let mut program = setup.to_vec();
    program.push(immediate(0x0D, COUNTER, 0, iterations));
    let start = program.len();
    program.extend(body);
    program.push(immediate(0x09, COUNTER, COUNTER, -1));
    let end = program.len();
    program.extend([branch(0x07, COUNTER, 0, end, start), NOP, BREAK]);
    program
}

fn registers() -> Vec<u32> {
    let mut setup = vec![
        immediate(0x0F, 1, 0, 0x8000),
        immediate(0x0D, 2, 0, 0x1234),
        immediate(0x0F, 3, 0, 0x7FFF),
        immediate(0x0D, 3, 3, 0xFFFF),
        immediate(0x09, 4, 0, -7),
        immediate(0x0D, 5, 0, 0xFFE),
        immediate(0x0D, 6, 0, 0x103),
        immediate(0x0D, 7, 0, 5),
    ];
    setup.extend((0..16).map(|vector| load_vector(LQV, vector, 0, 0, vector as i32)));
    setup
}

fn flags() -> Vec<u32> {
    vec![
        immediate(0x0D, 8, 0, 0xA5C3),
        immediate(0x0D, 9, 0, 0x3C5A),
        immediate(0x0D, 10, 0, 0x96),
        cop2(6, 8, 0, 0),
        cop2(6, 9, 1, 0),
        cop2(6, 10, 2, 0),
    ]
}

#[test]
fn computes_scalars_like_the_interpreter() {
    let body = [
        shift(0x00, 8, 2, 3),
        shift(0x02, 9, 1, 4),
        shift(0x03, 10, 1, 31),
        special(0x04, 11, 7, 2),
        special(0x06, 12, 7, 1),
        special(0x07, 13, 7, 1),
        special(SPECIAL_ADDU, 14, 1, 3),
        special(0x23, 15, 2, 4),
        special(0x24, 16, 3, 2),
        special(0x25, 17, 1, 2),
        special(0x26, 18, 3, 1),
        special(0x27, 19, 2, 4),
        special(0x2A, 20, 1, 2),
        special(0x2B, 21, 1, 2),
        immediate(0x09, 22, 4, 100),
        immediate(0x0A, 23, 4, -3),
        immediate(0x0B, 24, 4, 5),
        immediate(0x0C, 25, 3, 0xF0F0),
        immediate(0x0D, 26, 2, 0x1111),
        immediate(0x0E, 27, 3, 0xFFFF),
        immediate(0x0F, 28, 0, 0x4321),
        special(SPECIAL_ADDU, 0, 1, 3),
        immediate(0x0F, 0, 0, 0x4321),
        special(SPECIAL_ADDU, 2, 2, 7),
        special(0x00, 0, 0, 0),
    ];

    let counters = compare(&looped(&registers(), &body, 5), 10_000, false);

    assert!(counters.rsp_calls.get() > 0);
}

#[test]
fn loads_and_stores_scalars_like_the_interpreter() {
    let body = [
        immediate(0x28, 2, 5, 0),
        immediate(0x29, 2, 5, 1),
        immediate(0x2B, 3, 5, 0),
        immediate(0x2B, 1, 6, 0),
        immediate(0x29, 4, 6, 6),
        immediate(0x20, 8, 5, 0),
        immediate(0x21, 9, 5, 1),
        immediate(0x23, 10, 6, 0),
        immediate(0x24, 11, 5, 1),
        immediate(0x25, 12, 6, 1),
        immediate(0x23, 0, 6, 0),
        immediate(0x20, 13, 6, 0x10),
        immediate(0x09, 6, 6, 9),
    ];
    let program = looped(&registers(), &body, 6);

    compare(&program, 10_000, false);
    compare(&program, 10_000, true);
}

#[test]
fn branches_like_the_interpreter() {
    let mut program = registers();
    program.push(immediate(0x0D, COUNTER, 0, 4));
    let start = program.len();
    let base = start;
    program.extend([
        branch(0x04, 2, 2, base, base + 3),
        immediate(0x09, 8, 8, 1),
        NOP,
        branch(0x05, 2, 2, base + 3, base + 6),
        immediate(0x09, 9, 9, 1),
        NOP,
        branch(0x06, 4, 0, base + 6, base + 9),
        immediate(0x09, 10, 10, 1),
        NOP,
        branch(0x07, 4, 0, base + 9, base + 12),
        immediate(0x09, 11, 11, 1),
        NOP,
        regimm(0x00, 4, base + 12, base + 15),
        immediate(0x09, 12, 12, 1),
        NOP,
        regimm(0x01, 4, base + 15, base + 18),
        immediate(0x09, 13, 13, 1),
        NOP,
        regimm(0x10, 2, base + 18, base + 21),
        immediate(0x09, 14, 14, 1),
        NOP,
        regimm(0x11, 31, base + 21, base + 24),
        immediate(0x09, 15, 15, 1),
        NOP,
        jump(0x03, base + 31),
        immediate(0x09, 16, 16, 1),
        immediate(0x0D, 18, 0, 4 * (base as i32 + 33)),
        special(0x09, 19, 18, 0),
        NOP,
        jump(0x02, base + 36),
        NOP,
        special(0x08, 0, 31, 0),
        immediate(0x09, 17, 17, 1),
        immediate(0x09, 20, 20, 1),
        special(0x08, 0, 19, 0),
        NOP,
        immediate(0x09, COUNTER, COUNTER, -1),
        branch(0x07, COUNTER, 0, base + 37, start),
        NOP,
        immediate(0x0D, 21, 0, 4 * (base as i32 + 42)),
        special(0x08, 0, 21, 0),
        immediate(0x09, 22, 22, 1),
        BREAK,
    ]);

    let counters = compare(&program, 10_000, false);

    assert!(counters.rsp_calls.get() > 0);
}

fn nudge(
    recompiler: &mut Recompiler,
    interpreted: &mut Machine,
    compiled: &mut Machine,
    lead: bool,
) {
    for machine in [&mut *interpreted, &mut *compiled] {
        machine.bus.dmem_mut().settle();
    }
    interpreted.rsp.interpret(&mut interpreted.bus, 1, false);
    recompiler.run_rsp(&mut compiled.rsp, &mut compiled.bus, 1, false);
    assert_eq!(compiled.state(), interpreted.state());
    if lead {
        for machine in [interpreted, compiled] {
            machine.bus.dmem_mut().record();
        }
    }
}

#[test]
fn synchronizes_with_the_bus_like_the_interpreter() {
    let mut program = registers();
    program.push(immediate(0x0D, COUNTER, 0, 5));
    let start = program.len();
    program.extend([
        cop0(0, 8, 4),
        immediate(0x09, 9, 9, 1),
        cop0(4, 0, 7),
        immediate(0x09, 10, 10, 1),
        branch(0x04, 0, 0, start + 4, start + 6),
        cop0(0, 11, 4),
        immediate(0x09, COUNTER, COUNTER, -1),
        branch(0x07, COUNTER, 0, start + 7, start + 10),
        cop0(4, 0, 7),
        BREAK,
        jump(0x02, start),
        cop0(4, 0, 7),
    ]);

    for lead in [false, true] {
        let (mut recompiler, _) = recompiler();
        let mut interpreted = Machine::new(&program);
        let mut compiled = Machine::new(&program);
        if lead {
            interpreted.bus.dmem_mut().record();
            compiled.bus.dmem_mut().record();
        }
        for _ in 0..40 {
            let expected = interpreted.rsp.interpret(&mut interpreted.bus, 1_000, lead);
            let executed = recompiler.run_rsp(&mut compiled.rsp, &mut compiled.bus, 1_000, lead);
            assert_eq!(executed, expected.0);
            assert_eq!(compiled.state(), interpreted.state());
            if expected.0 == 0 {
                nudge(&mut recompiler, &mut interpreted, &mut compiled, lead);
            }
        }
    }
}

#[test]
fn stops_on_synchronizing_delay_slots_like_the_interpreter() {
    let mut program = registers();
    program.push(immediate(0x0D, COUNTER, 0, 6));
    let start = program.len();
    program.extend([
        immediate(0x09, COUNTER, COUNTER, -1),
        branch(0x07, COUNTER, 0, start + 1, start + 4),
        cop0(0, 8, 4),
        BREAK,
        immediate(0x0D, 12, 0, 4 * start as i32),
        special(0x08, 0, 12, 0),
        cop0(4, 0, 7),
    ]);

    for lead in [false, true] {
        let (mut recompiler, _) = recompiler();
        let mut interpreted = Machine::new(&program);
        let mut compiled = Machine::new(&program);
        if lead {
            interpreted.bus.dmem_mut().record();
            compiled.bus.dmem_mut().record();
        }
        for _ in 0..30 {
            let expected = interpreted.rsp.interpret(&mut interpreted.bus, 1_000, lead);
            let executed = recompiler.run_rsp(&mut compiled.rsp, &mut compiled.bus, 1_000, lead);
            assert_eq!(executed, expected.0);
            assert_eq!(compiled.state(), interpreted.state());
            nudge(&mut recompiler, &mut interpreted, &mut compiled, lead);
        }
    }
}

#[test]
fn hands_short_budgets_to_the_interpreter() {
    let body: Vec<u32> = (0..12).map(|index| immediate(0x09, 8, 8, index)).collect();
    let program = looped(&registers(), &body, 40);
    let (mut recompiler, _) = recompiler();
    let mut interpreted = Machine::new(&program);
    let mut compiled = Machine::new(&program);

    for steps in [9, 30, 7, 50, 5, 3, 64, 11, 100, 2, 13, 200] {
        let expected = interpreted
            .rsp
            .interpret(&mut interpreted.bus, steps, false);
        let executed = recompiler.run_rsp(&mut compiled.rsp, &mut compiled.bus, steps, false);
        assert_eq!(executed, expected.0);
        assert_eq!(compiled.state(), interpreted.state());
    }
}

#[test]
fn runs_long_budgets_in_chunks() {
    let body = [immediate(0x09, 8, 8, 3), immediate(0x09, 9, 9, 5)];

    let counters = compare(&looped(&[], &body, 3_000), 20_000, false);

    assert!(counters.rsp_calls.get() > 2);
}

#[test]
fn bounds_regions_and_blocks() {
    let mut program = registers();
    program.push(immediate(0x0D, COUNTER, 0, 3));
    let start = program.len();
    program.extend((0..70).map(|index| immediate(0x09, 8, 8, index)));
    for index in 0..70 {
        let here = program.len();
        program.extend([
            branch(0x04, 2, 0, here, here + 2),
            immediate(0x09, 9, 9, index),
        ]);
    }
    let end = program.len();
    program.extend([
        immediate(0x09, COUNTER, COUNTER, -1),
        branch(0x07, COUNTER, 0, end + 1, start),
        NOP,
        BREAK,
    ]);

    compare(&program, 20_000, false);
}

#[test]
fn rejects_code_it_cannot_compile() {
    let program = looped(
        &[],
        &[branch(0x04, 0, 0, 1, 4), branch(0x04, 0, 0, 2, 4), NOP, NOP],
        4,
    );
    let mut looping = program.clone();
    looping[1] = branch(0x04, 0, 0, 1, 1);
    looping[2] = branch(0x04, 0, 0, 2, 2);

    compare(&program, 1_000, false);
    let counters = compare(&looped(&[], &[NOP, NOP], 4), 1_000, false);
    assert!(counters.compiled.get() > 0);
    let (mut recompiler, counters) = recompiler();
    counters.refuse.set(true);
    compare_with(&mut recompiler, &looped(&[], &[NOP, NOP], 4), 1_000, false);
    assert_eq!(counters.rsp_calls.get(), 0);
}

#[test]
fn switches_programs_when_imem_changes() {
    let first = looped(&[], &[immediate(0x09, 8, 8, 1)], 4);
    let second = looped(&[], &[immediate(0x09, 8, 8, 2)], 4);
    let third = looped(&[], &[immediate(0x09, 8, 8, 3)], 4);
    let (mut recompiler, counters) = recompiler();

    compare_with(&mut recompiler, &first, 1_000, false);
    let compiled = counters.compiled.get();
    compare_with(&mut recompiler, &second, 1_000, false);
    compare_with(&mut recompiler, &first, 1_000, false);
    compare_with(&mut recompiler, &third, 1_000, false);
    compare_with(&mut recompiler, &first, 1_000, false);
    assert!(counters.compiled.get() > compiled);
    let mut sealed = first.clone();
    let end = sealed.len() - 1;
    sealed[end] = jump(0x02, 0);
    sealed.push(BREAK);
    compare_with(&mut recompiler, &sealed, 1_000, false);
    let compiled = counters.compiled.get();
    sealed.push(immediate(0x09, 8, 8, 9));
    compare_with(&mut recompiler, &sealed, 1_000, false);
    assert_eq!(counters.compiled.get(), compiled);
    drop(recompiler);
    assert!(counters.released.get() > 0);
}

fn vector_program(operations: &[u32]) -> Vec<u32> {
    let mut setup = registers();
    setup.extend(flags());
    looped(&setup, operations, 4)
}

#[test]
fn multiplies_vectors_like_the_interpreter() {
    let mut body = Vec::new();
    for (funct, element) in [
        (0x00, 0),
        (0x01, 1),
        (0x04, 2),
        (0x05, 3),
        (0x06, 4),
        (0x07, 5),
        (0x08, 6),
        (0x09, 7),
        (0x0C, 8),
        (0x0D, 9),
        (0x0E, 10),
        (0x0F, 15),
    ] {
        body.push(compute(
            funct,
            16 + funct % 8,
            funct % 16,
            (funct + 3) % 16,
            element,
        ));
        body.push(compute(
            funct,
            funct % 16,
            16 + funct % 8,
            (funct + 5) % 16,
            element,
        ));
    }

    let counters = compare(&vector_program(&body), 10_000, false);

    assert!(counters.rsp_calls.get() > 0);
}

#[test]
fn adds_and_compares_vectors_like_the_interpreter() {
    let mut body = Vec::new();
    for (index, funct) in [
        0x10, 0x11, 0x13, 0x14, 0x15, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29,
        0x2A, 0x2B, 0x2C, 0x2D, 0x33,
    ]
    .into_iter()
    .enumerate()
    {
        let index = index as u32;
        body.push(compute(
            funct,
            16 + index % 16,
            index % 16,
            (index + 7) % 16,
            index % 16,
        ));
        body.push(compute(
            0x0E,
            index % 16,
            (index + 2) % 16,
            16 + index % 16,
            0,
        ));
        body.extend(flags().into_iter().skip(index as usize % 3));
    }
    for element in [8, 9, 10, 11] {
        body.push(compute(0x1D, 20 + element, 0, 0, element));
    }
    body.extend([
        compute(0x30, 1, 2, 3, 4),
        compute(0x32, 2, 3, 4, 5),
        compute(0x31, 3, 4, 5, 6),
        compute(0x37, 4, 5, 6, 7),
    ]);

    compare(&vector_program(&body), 10_000, false);
}

#[test]
fn moves_vector_data_like_the_interpreter() {
    let mut body = Vec::new();
    for (kind, size) in [(1, 2), (2, 4), (3, 8), (4, 16)] {
        for element in [0, 2, 8, 12, 14, 1] {
            body.push(load_vector(kind, 20, 0, element, 3));
            body.push(store_vector(kind, 21, 0, element, 40 / size));
            body.push(load_vector(kind, 22, 5, element, 0));
            body.push(store_vector(kind, 23, 5, element, 0));
            body.push(load_vector(kind, 24, 7, element, 0));
            body.push(store_vector(kind, 25, 7, element, 1));
        }
    }
    for kind in [0, 5, 6, 7, 8, 9, 11] {
        for element in [0, 1] {
            body.push(load_vector(kind, 26, 0, element, 6));
            body.push(load_vector(kind, 27, 7, element, 1));
        }
    }
    for kind in [0, 5, 6, 7, 8, 9, 10, 11] {
        body.push(store_vector(kind, 26, 0, 0, 7));
    }
    for element in [0, 6, 14, 15] {
        body.push(cop2(0, 8, 3, element));
        body.push(cop2(0, 0, 3, element));
        body.push(cop2(4, 4, 28, element));
    }
    for control in [0, 1, 2, 3] {
        body.push(cop2(2, 9, control, 0));
        body.push(cop2(2, 0, control, 0));
        body.push(cop2(6, 4, control, 0));
    }
    let program = vector_program(&body);

    compare(&program, 20_000, false);
    compare(&program, 20_000, true);
}
