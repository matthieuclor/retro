use std::{cell::Cell, rc::Rc};

use wasmi::{
    Caller, Func, Linker, Memory, MemoryType, Module, Nullable, Ref, RefType, Store, Table,
    TableType,
};

use super::*;
use crate::{
    Bus, Console, RamSize, Vector, bus::tests::test_rom, console::tests::console,
    cpu::tests::IMAGE_SIZE, rdp::Effects,
};

const CPU_BASE: usize = 0x8000;
const CODE_BASE: usize = 0x1000;
const DIRECTORY_BASE: usize = 0x4000;
const FUNCTIONS_BASE: usize = 0x1_0000;
const RDRAM_BASE: usize = 0x10_0000;
const RSP_BASE: usize = 0x2000;
const LENGTH_BASE: usize = 0x2FF0;
const DMEM_BASE: usize = 0x3000;
const ENTRIES_BASE: usize = RDRAM_BASE;
const PAGES: u32 = 0xA0;
const BASE: u32 = 0x8000_0400;
const NOP: u32 = 0;
const TLBWI: u32 = 0x4200_0002;
const IMEM: u32 = 0x0400_1000;
const SP_STATUS: u32 = 0x0404_0010;
const MI_INTERRUPT: u32 = 0x0430_0008;
const HANDLER: [u32; 4] = [0x401A_7000, 0x275A_0004, 0x409A_7000, 0x4200_0018];

type Arguments = (i32, i32, i32, i32, i32, i32, i32, i32);

#[derive(Clone, Copy)]
struct Host {
    rsp: *mut Rsp,
    bus: *mut Bus,
    bytes: *mut u8,
    entries: *mut u64,
    capacity: usize,
    length: *mut u32,
}

struct Data {
    cpu: Cpu,
    host: Host,
}

impl Host {
    fn export(&self, data: &mut [u8]) {
        let rsp = unsafe { &*self.rsp };
        let image = rsp.image();
        data[RSP_BASE..RSP_BASE + image.len()].copy_from_slice(&image);
        let bytes = unsafe { std::slice::from_raw_parts(self.bytes, crate::dmem::SIZE) };
        data[DMEM_BASE..DMEM_BASE + bytes.len()].copy_from_slice(bytes);
        let length = unsafe { *self.length };
        let entries = unsafe { std::slice::from_raw_parts(self.entries, length as usize) };
        for (chunk, entry) in data[ENTRIES_BASE..]
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(entries)
        {
            *chunk = entry.to_le_bytes();
        }
        data[LENGTH_BASE..LENGTH_BASE + 4].copy_from_slice(&length.to_le_bytes());
    }

    fn import(&self, data: &[u8]) {
        let rsp = unsafe { &mut *self.rsp };
        rsp.restore_image(&data[RSP_BASE..]);
        let bytes = unsafe { std::slice::from_raw_parts_mut(self.bytes, crate::dmem::SIZE) };
        bytes.copy_from_slice(&data[DMEM_BASE..DMEM_BASE + bytes.len()]);
        let length = u32::from_le_bytes(data[LENGTH_BASE..LENGTH_BASE + 4].try_into().unwrap());
        let count = (length as usize).min(self.capacity);
        let entries = unsafe { std::slice::from_raw_parts_mut(self.entries, count) };
        for (entry, chunk) in entries
            .iter_mut()
            .zip(data[ENTRIES_BASE..].as_chunks::<8>().0)
        {
            *entry = u64::from_le_bytes(*chunk);
        }
        unsafe { *self.length = length };
    }
}

#[derive(Default, Clone)]
pub(super) struct Counters {
    pub calls: Rc<Cell<u32>>,
    pub rsp_calls: Rc<Cell<u32>>,
    pub compiled: Rc<Cell<u32>>,
    pub refuse: Rc<Cell<bool>>,
    pub released: Rc<Cell<u32>>,
}

pub(super) struct Interpreter {
    engine: wasmi::Engine,
    store: Store<Data>,
    linker: Linker<Data>,
    memory: Memory,
    table: Table,
    functions: Vec<Func>,
    counters: Counters,
}

impl Interpreter {
    pub(super) fn new(counters: Counters) -> Self {
        let engine = wasmi::Engine::default();
        let host = Host {
            rsp: std::ptr::null_mut(),
            bus: std::ptr::null_mut(),
            bytes: std::ptr::null_mut(),
            entries: std::ptr::null_mut(),
            capacity: 0,
            length: std::ptr::null_mut(),
        };
        let data = Data {
            cpu: Cpu::boot(BASE),
            host,
        };
        let mut store = Store::new(&engine, data);
        let memory = Memory::new(&mut store, MemoryType::new(PAGES, None)).unwrap();
        let null = Ref::null(RefType::Func);
        let table = Table::new(&mut store, TableType::new(RefType::Func, 1, None), null).unwrap();
        let mut linker = Linker::new(&engine);
        linker.define("env", "memory", memory).unwrap();
        linker.define("env", "table", table).unwrap();
        linker
            .func_wrap(
                "env",
                FLOAT,
                move |mut caller: Caller<'_, Data>, cpu: i32, word: i32| {
                    let range = cpu as usize..cpu as usize + IMAGE_SIZE;
                    let image = memory.data(&caller)[range.clone()].to_vec();
                    caller.data_mut().cpu.restore(&image);
                    let fault = Recompiler::float(&mut caller.data_mut().cpu, word as u32);
                    let image = caller.data().cpu.image();
                    memory.data_mut(&mut caller)[range].copy_from_slice(&image);
                    fault as i32
                },
            )
            .unwrap();
        linker
            .func_wrap(
                "env",
                RSP,
                move |mut caller: Caller<'_, Data>, _rsp: i32, _bus: i32, word: i32, pc: i32| {
                    let host = caller.data().host;
                    host.import(memory.data(&caller));
                    Recompiler::rsp(
                        unsafe { &mut *host.rsp },
                        unsafe { &mut *host.bus },
                        word as u32,
                        pc as u32,
                    );
                    host.export(memory.data_mut(&mut caller));
                },
            )
            .unwrap();
        Self {
            engine,
            store,
            linker,
            memory,
            table,
            functions: Vec::new(),
            counters,
        }
    }
}

impl Engine for Interpreter {
    fn compile(&mut self, module: &[u8]) -> Option<u32> {
        if self.counters.refuse.get() {
            return None;
        }
        self.counters.compiled.set(self.counters.compiled.get() + 1);
        let module = Module::new(&self.engine, module).unwrap();
        let instance = self
            .linker
            .instantiate_and_start(&mut self.store, &module)
            .unwrap();
        let function = instance.get_func(&self.store, EXPORT).unwrap();
        let reference = Ref::Func(Nullable::Val(function));
        self.table.grow(&mut self.store, 1, reference).unwrap();
        self.functions.push(function);
        Some(self.functions.len() as u32)
    }

    fn release(&mut self, _function: u32) {
        self.counters.released.set(self.counters.released.get() + 1);
    }

    fn call(&mut self, function: u32, entry: u32, machine: Machine<'_>, budget: u32) -> u32 {
        self.counters.calls.set(self.counters.calls.get() + 1);
        let data = self.memory.data_mut(&mut self.store);
        data[CPU_BASE..CPU_BASE + IMAGE_SIZE].copy_from_slice(&machine.cpu.image());
        data[CODE_BASE..CODE_BASE + machine.code.len()].copy_from_slice(machine.code);
        words(&mut data[DIRECTORY_BASE..], machine.directory);
        words(&mut data[FUNCTIONS_BASE..RDRAM_BASE], machine.functions);
        let length = machine.code.len() << CODE_PAGE_SHIFT;
        let rdram = unsafe { std::slice::from_raw_parts_mut(machine.rdram, length) };
        data[RDRAM_BASE..RDRAM_BASE + length].copy_from_slice(rdram);
        let fences = RDRAM_BASE + length;
        for (bytes, fence) in data[fences..]
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(machine.fences)
        {
            *bytes = fence.get().to_le_bytes();
        }
        let arguments = (
            CPU_BASE as i32,
            RDRAM_BASE as i32,
            CODE_BASE as i32,
            DIRECTORY_BASE as i32,
            FUNCTIONS_BASE as i32,
            budget as i32,
            entry as i32,
            fences as i32,
        );
        let used = self.functions[function as usize - 1]
            .typed::<Arguments, i32>(&self.store)
            .unwrap()
            .call(&mut self.store, arguments)
            .unwrap();
        let data = self.memory.data(&self.store);
        machine.cpu.restore(&data[CPU_BASE..CPU_BASE + IMAGE_SIZE]);
        rdram.copy_from_slice(&data[RDRAM_BASE..RDRAM_BASE + length]);
        used as u32
    }

    fn call_rsp(&mut self, function: u32, entry: u32, machine: RspMachine<'_>, budget: u32) -> u64 {
        self.counters
            .rsp_calls
            .set(self.counters.rsp_calls.get() + 1);
        let host = Host {
            rsp: &raw mut *machine.rsp,
            bus: machine.bus,
            bytes: machine.bytes,
            entries: machine.entries,
            capacity: machine.capacity,
            length: machine.length,
        };
        self.store.data_mut().host = host;
        host.export(self.memory.data_mut(&mut self.store));
        let arguments = (
            RSP_BASE as i32,
            0,
            DMEM_BASE as i32,
            ENTRIES_BASE as i32,
            LENGTH_BASE as i32,
            machine.stride as i32,
            budget as i32,
            entry as i32,
        );
        let result = self.functions[function as usize - 1]
            .typed::<Arguments, i64>(&self.store)
            .unwrap()
            .call(&mut self.store, arguments)
            .unwrap();
        host.import(self.memory.data(&self.store));
        result as u64
    }
}

fn words(data: &mut [u8], values: &[u32]) {
    for (bytes, value) in data.as_chunks_mut::<4>().0.iter_mut().zip(values) {
        *bytes = value.to_le_bytes();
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
    (opcode << 26) | ((BASE + 4 * index as u32) >> 2 & 0x03FF_FFFF)
}

fn float(fmt: u32, ft: u32, fs: u32, fd: u32, funct: u32) -> u32 {
    (0x11 << 26) | (fmt << 21) | (ft << 16) | (fs << 11) | (fd << 6) | funct
}

fn float_branch(kind: u32, from: usize, to: usize) -> u32 {
    float(0x08, kind, 0, 0, 0) | (to as i32 - from as i32 - 1) as u32 & 0xFFFF
}

fn float_loop(program: &mut Vec<u32>, body: &[u32]) {
    program.push(immediate(0x0D, 1, 0, 40));
    let start = program.len();
    program.extend(body);
    program.push(immediate(0x09, 1, 1, -1));
    let end = program.len();
    program.extend([branch(0x05, 1, 0, end, start), NOP]);
}

fn idle(index: usize) -> [u32; 2] {
    [branch(0x04, 0, 0, index, index), NOP]
}

fn load_address(register: u32, address: u32) -> [u32; 2] {
    [
        immediate(0x0F, register, 0, (address >> 16) as i32),
        immediate(0x0D, register, register, (address & 0xFFFF) as i32),
    ]
}

#[derive(Debug, PartialEq)]
struct RspState {
    gpr: Vec<u32>,
    vpr: Vec<Vector>,
    dmem: Vec<u8>,
    pcs: (u32, u32),
    registers: [u32; 2],
}

fn rsp_state(console: &Console) -> RspState {
    let bus = console.bus();
    RspState {
        gpr: (0..32).map(|index| console.rsp().gpr(index)).collect(),
        vpr: (0..32).map(|index| console.rsp().vpr(index)).collect(),
        dmem: bus.dmem().to_vec(),
        pcs: bus.rsp_pc(),
        registers: [SP_STATUS, MI_INTERRUPT].map(|address| bus.read_u32(address)),
    }
}

fn compare(program: &[u32], cycles: u64) -> (Console, Counters) {
    compare_with_microcode(program, &[], cycles)
}

fn compare_with_microcode(program: &[u32], microcode: &[u32], cycles: u64) -> (Console, Counters) {
    compare_with_counters(program, microcode, cycles, Counters::default())
}

fn compare_with_counters(
    program: &[u32],
    microcode: &[u32],
    cycles: u64,
    counters: Counters,
) -> (Console, Counters) {
    let prepare = |console: &mut Console| {
        for (index, word) in HANDLER.iter().enumerate() {
            console.bus_mut().write_u32(4 * index as u32, *word);
            console.bus_mut().write_u32(0x180 + 4 * index as u32, *word);
        }
        for (index, word) in microcode.iter().enumerate() {
            console.bus_mut().write_u32(IMEM + 4 * index as u32, *word);
        }
    };
    let mut interpreted = console(program);
    prepare(&mut interpreted);
    interpreted.run(cycles);
    let mut recompiler = Recompiler::new(Box::new(Interpreter::new(counters.clone())));
    let mut compiled = console(program);
    prepare(&mut compiled);
    compiled.run_with(cycles, Some(&mut recompiler));
    interpreted.cpu_mut().take_mapped_access();
    compiled.cpu_mut().take_mapped_access();
    assert_eq!(compiled.cpu(), interpreted.cpu());
    assert!(compiled.bus().rdram() == interpreted.bus().rdram());
    assert_eq!(rsp_state(&compiled), rsp_state(&interpreted));
    (compiled, counters)
}

#[test]
fn computes_like_the_interpreter() {
    let program = [
        immediate(0x0D, 1, 0, 40),
        immediate(0x0F, 2, 0, 0x8000),
        immediate(0x0D, 3, 0, 0x1234),
        immediate(0x0F, 4, 0, 0x7FFF),
        immediate(0x0D, 4, 4, 0xFFFF),
        shift(0x3C, 5, 3, 3),
        immediate(0x19, 6, 0, -7),
        special(0x26, 3, 3, 1),
        shift(0x00, 7, 3, 5),
        shift(0x02, 8, 2, 3),
        shift(0x03, 9, 5, 4),
        special(0x04, 10, 1, 3),
        special(0x06, 11, 1, 2),
        special(0x07, 12, 1, 5),
        special(0x0F, 0, 0, 0),
        special(0x14, 13, 1, 3),
        special(0x16, 14, 1, 2),
        special(0x17, 15, 1, 2),
        special(0x21, 16, 4, 3),
        special(0x23, 17, 2, 3),
        special(0x24, 18, 5, 3),
        special(0x25, 19, 5, 3),
        special(0x26, 20, 5, 3),
        special(0x27, 21, 5, 3),
        special(0x2A, 22, 2, 3),
        special(0x2B, 23, 2, 3),
        special(0x2D, 24, 5, 6),
        special(0x2F, 25, 5, 6),
        shift(0x38, 7, 5, 7),
        shift(0x3A, 8, 5, 7),
        shift(0x3B, 9, 2, 7),
        shift(0x3C, 10, 3, 1),
        shift(0x3E, 11, 5, 1),
        shift(0x3F, 12, 2, 1),
        immediate(0x09, 13, 3, -100),
        immediate(0x0A, 14, 6, -3),
        immediate(0x0B, 15, 6, 5),
        immediate(0x0C, 16, 6, 0xF0F0),
        immediate(0x0D, 17, 2, 0x1111),
        immediate(0x0E, 18, 6, 0xFFFF),
        immediate(0x19, 19, 5, 0x7FFF),
        special(0x20, 20, 3, 1),
        immediate(0x08, 21, 3, 100),
        special(0x22, 22, 3, 1),
        special(0x2C, 23, 5, 3),
        immediate(0x18, 24, 5, -1),
        special(0x2E, 25, 5, 3),
        special(0x11, 0, 3, 0),
        special(0x13, 0, 5, 0),
        special(0x10, 26, 0, 0),
        special(0x12, 27, 0, 0),
        immediate(0x2F, 0, 2, 0),
        special(0x21, 0, 3, 3),
        immediate(0x0F, 29, 0, 0x1234),
        immediate(0x09, 1, 1, -1),
        branch(0x05, 1, 0, 54, 7),
        special(0x21, 28, 28, 1),
        idle(56)[0],
        NOP,
    ];

    let (_, counters) = compare(&program, 20_000);

    assert!(counters.calls.get() > 0);
}

#[test]
fn multiplies_and_divides_like_the_interpreter() {
    let mut program = vec![
        immediate(0x0D, 1, 0, 30),
        immediate(0x0F, 2, 0, 0x8000),
        immediate(0x19, 3, 0, -1),
        immediate(0x0D, 4, 0, 7),
        shift(0x3C, 5, 2, 0),
    ];
    for (operation, left, right) in [
        (0x18, 1, 2),
        (0x19, 1, 2),
        (0x1A, 2, 3),
        (0x1A, 1, 0),
        (0x1A, 3, 0),
        (0x1A, 2, 4),
        (0x1B, 1, 0),
        (0x1B, 2, 4),
        (0x1E, 5, 3),
        (0x1E, 3, 0),
        (0x1E, 1, 0),
        (0x1E, 5, 4),
        (0x1F, 5, 0),
        (0x1F, 5, 4),
    ] {
        program.push(special(operation, 0, left, right));
        program.push(special(0x12, 6 + operation % 8, 0, 0));
        program.push(special(0x10, 16 + operation % 8, 0, 0));
    }
    let end = program.len();
    program.extend([
        immediate(0x09, 1, 1, -1),
        branch(0x07, 1, 0, end + 1, 5),
        NOP,
    ]);
    program.extend(idle(end + 3));

    compare(&program, 20_000);
}

#[test]
fn charges_uncached_fetches_like_the_interpreter() {
    let mut program = vec![immediate(0x0D, 1, 0, 40)];
    program.extend(load_address(2, 0xA000_0400 + 4 * 5));
    program.extend([special(0x08, 0, 2, 0), NOP]);
    let start = program.len();
    program.extend([immediate(0x09, 3, 3, 2), immediate(0x09, 1, 1, -1)]);
    let end = program.len();
    program.extend([branch(0x05, 1, 0, end, start), NOP]);
    program.extend(idle(end + 2));

    let (console, _) = compare(&program, 20_000);

    assert_eq!(console.cpu().gpr(3), 80);
}

fn move_to_cop0(rt: u32, rd: u32) -> u32 {
    0x4080_0000 | rt << 16 | rd << 11
}

fn map_page(entry_hi: u32, low: [u32; 2], index: u32) -> Vec<u32> {
    let mut program = load_address(4, entry_hi).to_vec();
    program.extend([
        move_to_cop0(4, 10),
        immediate(0x0D, 5, 0, low[0] as i32),
        move_to_cop0(5, 2),
        immediate(0x0D, 6, 0, low[1] as i32),
        move_to_cop0(6, 3),
        move_to_cop0(0, 5),
        immediate(0x0D, 6, 0, index as i32),
        move_to_cop0(6, 0),
        TLBWI,
    ]);
    program
}

#[test]
fn compiles_code_reached_through_the_tlb() {
    const WRITABLE: [u32; 2] = [0x07, 0x47];
    let lengths = [map_page(0, WRITABLE, 0).len(), load_address(0, 0).len()];
    let start = 1 + 2 * lengths[0] + 3 * lengths[1] + 2;
    let mut program = vec![immediate(0x0D, 1, 0, 40)];
    program.extend(map_page(0x0040_0000, WRITABLE, 0));
    program.extend(map_page(0x0060_0000, [0x83, 0x83], 1));
    program.extend(load_address(11, 0x0040_1800));
    program.extend(load_address(12, 0x0060_0000));
    program.extend(load_address(2, 0x0040_0400 + 4 * start as u32));
    program.extend([special(0x08, 0, 2, 0), NOP]);
    assert_eq!(program.len(), start);
    program.extend(load_address(9, 0x8000_2000));
    program.extend([
        immediate(0x09, 3, 3, 2),
        immediate(0x2B, 3, 9, 0),
        immediate(0x23, 10, 9, 0),
        immediate(0x2B, 3, 11, 0),
        immediate(0x23, 13, 11, 0),
        immediate(0x2F, 0x19, 11, 0),
        immediate(0x21, 14, 12, 2),
        immediate(0x2B, 3, 12, 0),
        immediate(0x23, 15, 12, 1),
        immediate(0x09, 1, 1, -1),
    ]);
    let end = program.len();
    program.extend([branch(0x05, 1, 0, end, start + 2), NOP]);
    let after = program.len();
    let idle_at = after + 4 + lengths[1] + lengths[0] + 2 * lengths[1] + 4;
    program.extend([branch(0x05, 8, 0, after, idle_at), NOP]);
    program.extend(load_address(
        7,
        BASE + 4 * (after as u32 + 4 + lengths[1] as u32),
    ));
    program.extend([special(0x08, 0, 7, 0), NOP]);
    program.push(immediate(0x0D, 8, 0, 1));
    program.push(immediate(0x0D, 1, 0, 40));
    program.extend(map_page(0x0080_0000, WRITABLE, 0));
    program.extend(load_address(11, 0x0080_1800));
    program.extend(load_address(2, 0x0080_0400 + 4 * start as u32));
    program.extend([special(0x08, 0, 2, 0), NOP]);
    assert_eq!(program.len(), idle_at);
    program.extend(idle(idle_at));

    let (console, counters) = compare(&program, 150_000);

    let idle_pc = 0x0080_0400 + 4 * idle_at as u32;
    assert_eq!(console.cpu().gpr(3), 160);
    assert_eq!(console.cpu().gpr(13), 160);
    assert_eq!(console.bus().read_u32(0x1800), 160);
    assert!((idle_pc..=idle_pc + 4).contains(&(console.cpu().pc() as u32)));
    assert!(counters.calls.get() > 0);
    assert!(counters.released.get() > 0);
}

#[test]
fn accesses_memory_like_the_interpreter() {
    let mut program = vec![immediate(0x0D, 1, 0, 24)];
    program.extend(load_address(10, 0x8000_2000));
    program.extend(load_address(11, 0xA000_2100));
    program.extend(load_address(12, 0x89AB_CDEF));
    program.extend([shift(0x3C, 13, 12, 0), special(0x25, 13, 13, 12)]);
    let start = program.len();
    program.extend([
        immediate(0x28, 12, 10, 0),
        immediate(0x29, 12, 10, 2),
        immediate(0x2B, 12, 10, 4),
        immediate(0x3F, 13, 10, 8),
        immediate(0x20, 20, 10, 3),
        immediate(0x24, 21, 10, 3),
        immediate(0x21, 22, 10, 2),
        immediate(0x25, 23, 10, 2),
        immediate(0x23, 24, 10, 4),
        immediate(0x27, 25, 10, 4),
        immediate(0x37, 26, 10, 8),
        immediate(0x2B, 12, 11, 0),
        immediate(0x23, 27, 11, 0),
        immediate(0x23, 0, 10, 4),
        special(0x21, 12, 12, 1),
        immediate(0x09, 10, 10, 16),
        immediate(0x09, 1, 1, -1),
    ]);
    let end = program.len();
    program.extend([branch(0x05, 1, 0, end, start), NOP]);
    program.extend(idle(end + 2));

    compare(&program, 20_000);
}

#[test]
fn operates_the_data_cache_like_the_interpreter() {
    let mut program = vec![immediate(0x0D, 1, 0, 1000)];
    program.extend(load_address(10, 0x8000_2000));
    program.extend(load_address(11, 0xA000_2100));
    program.extend(load_address(13, 0x0000_1000));
    let start = program.len();
    program.extend([
        immediate(0x2B, 12, 10, 0),
        immediate(0x2F, 0x19, 10, 0),
        immediate(0x23, 21, 10, 0),
        immediate(0x2B, 12, 10, 16),
        immediate(0x2F, 0x15, 10, 16),
        immediate(0x2B, 12, 10, 32),
        immediate(0x2F, 0x01, 10, 32),
        immediate(0x2F, 0x0D, 10, 48),
        immediate(0x2F, 0x0D, 10, 48),
        immediate(0x2F, 0x11, 10, 48),
        immediate(0x2B, 12, 10, 0x2040),
        immediate(0x2F, 0x11, 10, 64),
        immediate(0x2B, 12, 10, 0x2000),
        immediate(0x2F, 0x0D, 10, 0),
        immediate(0x2F, 0x09, 11, 0),
        immediate(0x2F, 0x05, 10, 0),
        immediate(0x2F, 0x1D, 10, 0),
        immediate(0x2F, 0x01, 13, 0),
        immediate(0x23, 20, 10, 16),
        immediate(0x2F, 0x10, 10, 0),
        special(0x21, 12, 12, 1),
        immediate(0x09, 10, 10, 16),
        immediate(0x09, 1, 1, -1),
    ]);
    let end = program.len();
    program.extend([branch(0x05, 1, 0, end, start), NOP]);
    program.extend(idle(end + 2));

    let (console, counters) = compare(&program, 40_000);

    assert!(console.cpu().gpr(1) > 0);
    assert!(counters.calls.get() > 0);
}

#[test]
fn moves_the_status_register_like_the_interpreter() {
    const STATUS: u32 = 12 << 11;
    let mut program = vec![immediate(0x0D, 1, 0, 24)];
    let start = program.len();
    program.extend([
        0x4014_0000 | STATUS,
        0x4035_0000 | STATUS,
        immediate(0x0D, 22, 20, 0x0100),
        0x4096_0000 | STATUS,
        0x4017_0000 | STATUS,
        0x40B5_0000 | STATUS,
        0x4018_4800,
        immediate(0x09, 1, 1, -1),
    ]);
    let end = program.len();
    program.extend([branch(0x05, 1, 0, end, start), 0x4094_0000 | STATUS]);
    program.extend(idle(end + 2));

    let (console, counters) = compare(&program, 40_000);

    assert_eq!(console.cpu().gpr(23), console.cpu().gpr(22));
    assert!(counters.calls.get() > 0);
}

fn stop_before_pending_page(access: u32, effects: Effects) -> u64 {
    let mut bus = Bus::new(&test_rom(), RamSize::Base);
    let mut program = load_address(2, 0x8000_3000).to_vec();
    program.extend([immediate(access, 1, 2, 0), branch(0x04, 0, 0, 3, 0), NOP]);
    for (index, word) in program.iter().enumerate() {
        bus.write_u32(BASE - 0x8000_0000 + 4 * index as u32, *word);
    }
    bus.rdram_mut().issue(&effects);
    bus.rdram_mut().complete();
    let mut cpu = Cpu::boot(BASE);
    let mut recompiler = Recompiler::new(Box::new(Interpreter::new(Counters::default())));
    for _ in 0..THRESHOLD {
        recompiler.run(&mut cpu, &mut bus, 1_000);
    }
    cpu.pc()
}

#[test]
fn leaves_pages_the_rdp_still_uses_to_the_interpreter() {
    let effects = |reads, writes| Effects {
        reads,
        writes: [writes, None],
        sync: false,
        clocks: 0,
    };
    let stopped = 0xFFFF_FFFF_8000_0408;

    assert_eq!(
        stop_before_pending_page(0x23, effects(None, Some(0x3000..0x3004))),
        stopped
    );
    assert_eq!(
        stop_before_pending_page(0x2B, effects(Some(0x3000..0x3004), None)),
        stopped
    );
    assert_ne!(
        stop_before_pending_page(0x23, effects(Some(0x3000..0x3004), None)),
        stopped
    );
}

#[test]
fn leaves_faults_and_devices_to_the_interpreter() {
    let mut program = vec![immediate(0x0D, 1, 0, 40), immediate(0x0D, 21, 0, 5)];
    program.extend(load_address(2, 0x7FFF_FFFF));
    program.extend(load_address(3, 0x8000_0000));
    program.push(shift(0x3C, 3, 3, 0));
    program.extend(load_address(4, 0xA440_0010));
    program.extend(load_address(5, 0x8000_2001));
    program.extend(load_address(9, 0x8000_0000));
    program.extend(load_address(16, 0x8000_2000));
    program.extend([shift(0x3C, 16, 16, 0), shift(0x3E, 16, 16, 0)]);
    program.extend(load_address(18, 0x0000_1000));
    program.extend(load_address(19, BASE));
    let start = program.len();
    let end = start + 29;
    program.extend([
        special(0x20, 6, 2, 1),
        immediate(0x08, 7, 2, 1),
        special(0x22, 8, 9, 1),
        special(0x2C, 10, 3, 3),
        immediate(0x18, 11, 3, -1),
        special(0x2E, 12, 3, 1),
        special(0x34, 0, 1, 1),
        special(0x36, 0, 1, 1),
        special(0x30, 0, 1, 0),
        special(0x31, 0, 0, 1),
        special(0x32, 0, 1, 0),
        special(0x33, 0, 0, 1),
        regimm(0x08, 1, 0, 1),
        regimm(0x09, 1, 0, 1),
        regimm(0x0A, 1, 0, 1),
        regimm(0x0B, 1, 0, 1),
        regimm(0x0C, 1, 0, 1),
        regimm(0x0E, 1, 0, 1),
        immediate(0x23, 13, 4, 0),
        immediate(0x23, 14, 5, 0),
        immediate(0x2B, 1, 5, 0),
        immediate(0x23, 15, 16, 0),
        immediate(0x23, 17, 18, 0),
        immediate(0x09, 1, 1, -1),
        branch(0x05, 1, 21, start + 24, start + 27),
        NOP,
        immediate(0x2B, 0, 19, 4 * (end as i32 + 2)),
        special(0x1C, 0, 1, 1),
        immediate(0x09, 20, 20, 1),
    ]);
    program.extend([branch(0x05, 1, 0, end, start), NOP, NOP]);
    program.extend(idle(end + 3));

    let (_, counters) = compare(&program, 40_000);

    assert!(counters.released.get() > 0);
}

#[test]
fn computes_floats_like_the_interpreter() {
    let mut program = load_address(2, 0x8000_3000).to_vec();
    program.extend([
        immediate(0x0F, 3, 0, 0x3FC0),
        immediate(0x2B, 3, 2, 0),
        immediate(0x0F, 4, 0, 0x4010),
        immediate(0x2B, 4, 2, 4),
        immediate(0x0F, 5, 0, 0x4004),
        shift(0x3C, 5, 5, 0),
        immediate(0x3F, 5, 2, 8),
        immediate(0x0D, 6, 0, 1),
        immediate(0x2B, 6, 2, 20),
        immediate(0x0D, 14, 0, 2),
    ]);
    let outer = program.len();
    let mut body = vec![
        immediate(0x31, 0, 2, 0),
        immediate(0x31, 1, 2, 4),
        float(0x10, 1, 0, 2, 0x00),
        float(0x10, 1, 2, 3, 0x02),
        immediate(0x39, 3, 2, 12),
        immediate(0x35, 4, 2, 8),
        float(0x11, 4, 4, 6, 0x00),
        immediate(0x3D, 6, 2, 16),
        float(0x00, 6, 3, 0, 0),
        float(0x01, 7, 6, 0, 0),
        float(0x04, 1, 8, 0, 0),
        float(0x05, 7, 10, 0, 0),
        float(0x14, 0, 8, 9, 0x20),
        float(0x10, 1, 0, 0, 0x3C),
    ];
    let base = program.len() + 1;
    let at = |body: &Vec<u32>| base + body.len();
    body.push(float_branch(1, at(&body), at(&body) + 3));
    body.extend([NOP, immediate(0x09, 8, 8, 1), float(0x10, 1, 0, 0, 0x32)]);
    body.push(float_branch(0, at(&body), at(&body) + 3));
    body.extend([NOP, immediate(0x09, 9, 9, 1)]);
    body.push(float_branch(3, at(&body), at(&body) + 2));
    body.push(immediate(0x09, 10, 10, 1));
    body.push(float_branch(2, at(&body), at(&body) + 2));
    body.extend([
        immediate(0x09, 11, 11, 1),
        float(0x02, 12, 31, 0, 0),
        float(0x06, 13, 31, 0, 0),
        immediate(0x31, 12, 2, 20),
        float(0x10, 12, 12, 13, 0x00),
        float(0x03, 0, 0, 0, 0),
    ]);
    float_loop(&mut program, &body);
    program.extend([
        0x400F_6000,
        immediate(0x0F, 16, 0, 0x0400),
        special(0x26, 15, 15, 16),
        0x408F_6000,
    ]);
    float_loop(
        &mut program,
        &[
            immediate(0x31, 1, 2, 0),
            immediate(0x31, 3, 2, 4),
            float(0x10, 3, 1, 5, 0x00),
            immediate(0x39, 5, 2, 24),
            immediate(0x35, 2, 2, 8),
            immediate(0x3D, 2, 2, 32),
            float(0x00, 17, 5, 0, 0),
            float(0x04, 1, 7, 0, 0),
        ],
    );
    program.push(immediate(0x09, 14, 14, -1));
    let end = program.len();
    program.extend([branch(0x05, 14, 0, end, outer), NOP]);
    program.extend(idle(end + 2));

    let (_, counters) = compare(&program, 60_000);

    assert!(counters.calls.get() > 0);
}

#[test]
fn branches_like_the_interpreter() {
    let mut program = vec![immediate(0x0D, 1, 0, 30)];
    program.extend(load_address(11, BASE + 4 * 83));
    program.extend(load_address(4, 0xA440_0010));
    let start = program.len();
    let at = |offset: usize| start + offset;
    program.extend([
        immediate(0x0C, 2, 1, 3),
        branch(0x14, 2, 0, at(1), at(4)),
        immediate(0x09, 3, 3, 1),
        immediate(0x09, 4, 4, 1),
        branch(0x15, 2, 0, at(4), at(7)),
        immediate(0x09, 5, 5, 1),
        immediate(0x09, 6, 6, 1),
        branch(0x16, 2, 0, at(7), at(10)),
        immediate(0x09, 7, 7, 1),
        NOP,
        branch(0x17, 2, 0, at(10), at(13)),
        immediate(0x09, 8, 8, 1),
        NOP,
        regimm(0x10, 2, at(13), at(16)),
        NOP,
        NOP,
        regimm(0x11, 2, at(16), at(19)),
        special(0x21, 9, 9, 31),
        NOP,
        regimm(0x02, 2, at(19), at(22)),
        NOP,
        NOP,
        regimm(0x03, 2, at(22), at(25)),
        NOP,
        NOP,
        regimm(0x12, 2, at(25), at(28)),
        NOP,
        NOP,
        regimm(0x13, 2, at(28), at(31)),
        NOP,
        NOP,
        branch(0x06, 2, 0, at(31), at(34)),
        immediate(0x09, 12, 12, 1),
        NOP,
        branch(0x07, 2, 0, at(34), at(37)),
        immediate(0x09, 13, 13, 1),
        NOP,
        regimm(0x00, 2, at(37), at(40)),
        NOP,
        NOP,
        regimm(0x01, 2, at(40), at(43)),
        NOP,
        NOP,
        jump(0x03, 80),
        NOP,
        special(0x09, 14, 11, 0),
        NOP,
        jump(0x02, at(50)),
        NOP,
        NOP,
        NOP,
        branch(0x04, 0, 0, at(50), at(53)),
        0x4009_7800,
        NOP,
        branch(0x04, 0, 0, at(53), at(56)),
        immediate(0x23, 15, 4, 0),
        NOP,
        branch(0x04, 0, 0, at(56), at(59)),
        branch(0x04, 0, 0, at(57), at(60)),
        NOP,
        NOP,
        immediate(0x09, 1, 1, -1),
        branch(0x05, 1, 0, at(61), start),
        NOP,
    ]);
    program.extend(idle(program.len()));
    program.resize(80, NOP);
    program.extend([
        immediate(0x09, 10, 10, 1),
        special(0x08, 0, 31, 0),
        NOP,
        immediate(0x09, 10, 10, 2),
        special(0x08, 0, 14, 0),
        NOP,
    ]);

    compare(&program, 40_000);
}

#[test]
fn spins_inside_compiled_loops_until_the_budget_runs_out() {
    let program = [
        immediate(0x09, 20, 20, 1),
        immediate(0x09, 21, 21, 3),
        jump(0x02, 0),
        immediate(0x09, 22, 22, 1),
    ];

    let (_, counters) = compare(&program, 30_001);

    assert!(counters.calls.get() > 0);
}

fn microcode_loop(sync: u32) -> [u32; 8] {
    [
        immediate(0x09, 1, 1, 1),
        immediate(0x2B, 1, 0, 0x10),
        immediate(0x0C, 2, 1, 0x3F),
        immediate(0x05, 0, 2, -4),
        NOP,
        sync,
        0x0800_0000,
        NOP,
    ]
}

fn start_rsp() -> [u32; 4] {
    let [high, low] = load_address(4, 0xA404_0010);
    [
        high,
        low,
        immediate(0x0D, 5, 0, 1),
        immediate(0x2B, 5, 4, 0),
    ]
}

#[test]
fn leads_the_rsp_while_compiled_code_runs() {
    let mut program = start_rsp().to_vec();
    program.extend([
        immediate(0x09, 20, 20, 1),
        immediate(0x0A, 6, 20, 1500),
        branch(0x05, 6, 0, 6, 4),
        NOP,
        immediate(0x23, 7, 4, 0),
        immediate(0x0D, 5, 0, 2),
        immediate(0x2B, 5, 4, 0),
    ]);
    program.extend(idle(11));

    let (_, counters) = compare_with_microcode(&program, &microcode_loop(0x4003_2000), 20_000);

    assert!(counters.calls.get() > 0);
    assert!(counters.rsp_calls.get() > 0);
}

#[test]
fn catches_the_rsp_up_after_a_slow_instruction() {
    let mut program = start_rsp().to_vec();
    program.extend(load_address(9, 0xA000_2000));
    program.extend([
        immediate(0x09, 20, 20, 1),
        immediate(0x23, 8, 9, 0),
        immediate(0x0A, 6, 20, 400),
        branch(0x05, 6, 0, 9, 6),
        NOP,
    ]);
    program.extend(idle(11));

    let (_, counters) = compare_with_microcode(&program, &microcode_loop(0x4003_2000), 20_000);

    assert!(counters.rsp_calls.get() > 0);
}

#[test]
fn rewinds_the_rsp_when_the_cpu_reaches_it() {
    let mut program = start_rsp().to_vec();
    program.extend(load_address(9, 0xA400_0000));
    program.extend([
        immediate(0x09, 20, 20, 1),
        immediate(0x23, 7, 4, 0),
        immediate(0x23, 8, 9, 0x10),
        jump(0x02, 6),
        NOP,
    ]);

    let (_, counters) = compare_with_microcode(&program, &microcode_loop(NOP), 8_000);

    assert!(counters.rsp_calls.get() > 0);
}

#[test]
fn fast_forwards_while_the_rsp_runs_to_its_break() {
    let mut program = start_rsp().to_vec();
    program.extend(idle(4));
    let (_, counters) = compare_with_microcode(&program, &microcode_loop(0x0000_000D), 8_000);

    assert!(counters.rsp_calls.get() > 0);
}

#[test]
fn keeps_the_rsp_running_while_the_cpu_spins_uncompiled() {
    let mut program = start_rsp().to_vec();
    program.extend(idle(4));
    let counters = Counters::default();
    counters.refuse.set(true);

    let (compiled, _) = compare_with_counters(
        &program,
        &microcode_loop(0x4003_2000),
        8_000,
        counters.clone(),
    );

    assert_eq!(counters.compiled.get(), 0);
    assert!(compiled.rsp().gpr(1) > 0);
}

#[test]
fn skips_addresses_it_cannot_translate() {
    let counters = Counters::default();
    let mut recompiler = Recompiler::new(Box::new(Interpreter::new(counters.clone())));
    let mut bus = Bus::new(&test_rom(), RamSize::Base);
    let mut cpu = Cpu::boot(BASE);
    for pc in [
        0x0000_0000_8000_0400,
        0xFFFF_FFFF_8000_0402,
        0x0000_0000_0000_0400,
        0xFFFF_FFFF_8040_0000,
    ] {
        let mut image = cpu.image();
        image[crate::cpu::PC_OFFSET as usize..][..8].copy_from_slice(&u64::to_le_bytes(pc));
        cpu.restore(&image);

        assert_eq!(recompiler.run(&mut cpu, &mut bus, 100).used, 0, "{pc:#X}");
    }
    assert_eq!(counters.calls.get(), 0);
}
