mod rsp;
mod translate;
mod wasm;

pub use wasm::{EXPORT, FLOAT, RSP};

use translate::{ENTRY_BITS, Origin, Translation};

use std::cell::Cell;

use crate::{Bus, Cpu, Rsp, bus::CODE_PAGE_SHIFT, physical_address};

#[cfg(not(test))]
const THRESHOLD: u8 = u8::MAX;
#[cfg(test)]
const THRESHOLD: u8 = 16;
const ENTRY_MASK: u32 = (1 << ENTRY_BITS) - 1;
const SLOTS: usize = 1 << (CODE_PAGE_SHIFT - 2);
const MAPPED: usize = 2;
const PAGE_ENTRIES: usize = 3 * SLOTS;
const PAGE_BASE: u32 = !((1 << CODE_PAGE_SHIFT) - 1);
const NO_PAGE: u32 = 0;
const EMPTY: u32 = 0;
const REJECTED: u32 = u32::MAX;
const RSP_CHUNK: u64 = 4096;
const LIMIT: u64 = i32::MAX as u64;
const BUDGET_MASK: u64 = 0xFFFF_FFFF;
const PC_SHIFT: u32 = 32;
const NEXT_SHIFT: u32 = 48;
const STOP_SHIFT: u32 = 63;

pub struct Machine<'a> {
    pub cpu: &'a mut Cpu,
    pub rdram: *mut u8,
    pub code: &'a [u8],
    pub directory: &'a [u32],
    pub functions: &'a [u32],
    pub fences: &'a [Cell<u64>],
}

pub struct RspMachine<'a> {
    pub rsp: &'a mut Rsp,
    pub bus: *mut Bus,
    pub bytes: *mut u8,
    pub entries: *mut u64,
    pub capacity: usize,
    pub length: *mut u32,
    pub stride: u32,
}

pub trait Engine {
    fn compile(&mut self, module: &[u8]) -> Option<u32>;
    fn release(&mut self, function: u32);
    fn call(&mut self, function: u32, entry: u32, machine: Machine<'_>, budget: u32) -> u32;
    fn call_rsp(&mut self, function: u32, entry: u32, machine: RspMachine<'_>, budget: u32) -> u64;

    fn shares_memory(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Progress {
    pub used: u64,
    pub starved: bool,
}

pub struct Recompiler {
    engine: Box<dyn Engine>,
    directory: Vec<u32>,
    mapped: Vec<Option<u32>>,
    rejected: Option<u64>,
    stopped: Option<u64>,
    mapping: Vec<bool>,
    functions: Vec<u32>,
    lengths: Vec<u8>,
    hits: Vec<u8>,
    free: Vec<u32>,
    rsp: rsp::Code,
}

impl Recompiler {
    pub fn new(engine: Box<dyn Engine>) -> Self {
        Self {
            engine,
            directory: Vec::new(),
            mapped: Vec::new(),
            rejected: None,
            stopped: None,
            mapping: Vec::new(),
            functions: vec![EMPTY; PAGE_ENTRIES],
            lengths: vec![0; PAGE_ENTRIES],
            hits: vec![0; PAGE_ENTRIES],
            free: Vec::new(),
            rsp: rsp::Code::default(),
        }
    }

    pub fn float(cpu: &mut Cpu, word: u32) -> u32 {
        u32::from(cpu.compute_float(word))
    }

    pub fn rsp(rsp: &mut Rsp, bus: &mut Bus, word: u32, pc: u32) {
        rsp.assist(bus, word, pc);
    }

    pub(crate) fn run_rsp(&mut self, rsp: &mut Rsp, bus: &mut Bus, steps: u64, lead: bool) -> u64 {
        let written = bus.take_imem_written();
        self.rsp.select(written, bus.imem());
        let mut executed = 0;
        while executed < steps {
            let remaining = steps - executed;
            let (pc, next) = bus.rsp_pc();
            let compiled = (next == (pc + 4) & rsp::PC_MASK)
                .then(|| self.rsp.lookup(pc, &mut *self.engine))
                .flatten();
            let Some(code) = compiled.filter(|code| u64::from(code.length) <= remaining) else {
                let quota = if compiled.is_some() { remaining } else { 1 };
                let (count, stopped) = rsp.interpret(bus, quota, lead);
                executed += count;
                if stopped {
                    break;
                }
                continue;
            };
            let budget = remaining.min(RSP_CHUNK) as u32;
            let journal = bus.dmem_mut().journal(budget as usize);
            let machine = RspMachine {
                rsp: &mut *rsp,
                bus: &raw mut *bus,
                bytes: journal.bytes,
                entries: journal.entries,
                capacity: journal.capacity,
                length: journal.length,
                stride: journal.stride,
            };
            let result = self
                .engine
                .call_rsp(code.function, code.entry, machine, budget);
            let pc = (result >> PC_SHIFT) as u32 & rsp::PC_MASK;
            let next = (result >> NEXT_SHIFT) as u32 & rsp::PC_MASK;
            bus.set_rsp_pcs(pc, next);
            executed += u64::from(budget) - (result & BUDGET_MASK);
            if result >> STOP_SHIFT != 0 {
                break;
            }
        }
        executed
    }

    pub(crate) fn run(&mut self, cpu: &mut Cpu, bus: &mut Bus, budget: u64) -> Progress {
        if cpu.take_mapped_access()
            && let Some(page) = self.stopped.and_then(|pc| self.code_page(cpu, pc))
            && !self.mapping[page]
        {
            self.mapping[page] = true;
            self.invalidate(page);
        }
        for page in bus.take_dirty() {
            self.rejected = None;
            self.invalidate(page as usize);
        }
        let mut progress = Progress::default();
        while progress.used < budget && cpu.compilable() {
            let Some(slot) = self.lookup(cpu, bus) else {
                self.stopped = Some(cpu.pc());
                break;
            };
            let limit = (budget - progress.used).min(LIMIT) as u32;
            if u32::from(self.lengths[slot]) > limit {
                progress.starved = true;
                break;
            }
            let value = self.functions[slot];
            let (rdram, code, fences) = bus.memory();
            let machine = Machine {
                cpu,
                rdram,
                code,
                directory: &self.directory,
                functions: &self.functions,
                fences,
            };
            let remaining =
                self.engine
                    .call(value >> ENTRY_BITS, value & ENTRY_MASK, machine, limit);
            if remaining == limit {
                break;
            }
            progress.used += u64::from(limit.wrapping_sub(remaining));
        }
        progress
    }

    fn code_page(&self, cpu: &Cpu, pc: u64) -> Option<usize> {
        let (physical, _) = locate(cpu, pc)?;
        let page = (physical >> CODE_PAGE_SHIFT) as usize;
        (page < self.mapping.len()).then_some(page)
    }

    fn lookup(&mut self, cpu: &Cpu, bus: &mut Bus) -> Option<usize> {
        let pc = cpu.pc();
        if self.rejected == Some(pc) {
            return None;
        }
        self.rejected = None;
        let (physical, segment) = locate(cpu, pc)?;
        if physical >= bus.rdram_size() {
            return None;
        }
        let virtual_address = pc as u32;
        let page = (physical >> CODE_PAGE_SHIFT) as usize;
        if self.directory.is_empty() {
            let pages = (bus.rdram_size() >> CODE_PAGE_SHIFT) as usize;
            self.directory = vec![NO_PAGE; pages];
            self.mapped = vec![None; pages];
            self.mapping = vec![false; pages];
        }
        if self.directory[page] == NO_PAGE {
            self.directory[page] = self.allocate();
        }
        if segment == MAPPED {
            let base = virtual_address & PAGE_BASE;
            if self.mapped[page] != Some(base) {
                self.clear(page, MAPPED);
                self.mapped[page] = Some(base);
            }
        }
        let entry = self.entry(page, segment, physical);
        match self.functions[entry] {
            EMPTY => {
                let hits = &mut self.hits[entry];
                *hits += 1;
                if *hits < THRESHOLD {
                    return None;
                }
                let base = physical & !((1 << CODE_PAGE_SHIFT) - 1);
                let words: Vec<u32> = (0..SLOTS as u32)
                    .map(|index| bus.read_u32(base + 4 * index))
                    .collect();
                let known = |block: u64| {
                    let value = self.functions[self.entry(page, segment, block as u32)];
                    value != EMPTY && value != REJECTED
                };
                let ram_size = bus.rdram_size();
                let shared = self.engine.shares_memory();
                let float = cpu.float_mode();
                let origin = Origin {
                    physical,
                    tlb: self.mapping[page],
                };
                let compiled =
                    translate::translate(pc, origin, &words, ram_size, float, shared, known)
                        .and_then(|Translation { module, entries }| {
                            Some((self.engine.compile(&module)?, entries))
                        });
                bus.mark_code(page);
                let Some((function, entries)) = compiled else {
                    self.functions[entry] = REJECTED;
                    self.rejected = Some(pc);
                    return None;
                };
                for (index, &(block, length)) in entries.iter().enumerate() {
                    let slot = self.entry(page, segment, block as u32);
                    self.functions[slot] = (function << ENTRY_BITS) | index as u32;
                    self.lengths[slot] = length;
                }
                Some(entry)
            }
            REJECTED => {
                self.rejected = Some(pc);
                None
            }
            _ => Some(entry),
        }
    }

    fn entry(&self, page: usize, segment: usize, physical: u32) -> usize {
        self.directory[page] as usize / 4 + segment * SLOTS + (physical as usize >> 2) % SLOTS
    }

    fn allocate(&mut self) -> u32 {
        self.free.pop().unwrap_or_else(|| {
            let offset = 4 * self.functions.len() as u32;
            self.functions
                .resize(self.functions.len() + PAGE_ENTRIES, EMPTY);
            self.lengths.resize(self.lengths.len() + PAGE_ENTRIES, 0);
            self.hits.resize(self.hits.len() + PAGE_ENTRIES, 0);
            offset
        })
    }

    fn invalidate(&mut self, page: usize) {
        let offset = self.directory.get(page).copied().unwrap_or(NO_PAGE);
        if offset == NO_PAGE {
            return;
        }
        let segments = if self.mapped[page].take().is_some() {
            MAPPED + 1
        } else {
            MAPPED
        };
        for segment in 0..segments {
            self.clear(page, segment);
        }
        self.directory[page] = NO_PAGE;
        self.free.push(offset);
    }

    fn clear(&mut self, page: usize, segment: usize) {
        let start = self.directory[page] as usize / 4 + segment * SLOTS;
        for entry in start..start + SLOTS {
            let value = std::mem::replace(&mut self.functions[entry], EMPTY);
            if value != EMPTY && value != REJECTED && value & ENTRY_MASK == 0 {
                self.engine.release(value >> ENTRY_BITS);
            }
            self.hits[entry] = 0;
        }
    }
}

impl Drop for Recompiler {
    fn drop(&mut self) {
        for page in 0..self.directory.len() {
            self.invalidate(page);
        }
        self.rsp.release(&mut *self.engine);
    }
}

#[cfg(test)]
mod tests;

fn locate(cpu: &Cpu, pc: u64) -> Option<(u32, usize)> {
    let virtual_address = pc as u32;
    if pc != virtual_address as i32 as u64 || virtual_address & 3 != 0 {
        return None;
    }
    match physical_address(virtual_address) {
        Some(physical) => Some((physical, (virtual_address >> 29) as usize & 1)),
        None => Some((cpu.code_address(pc)?, MAPPED)),
    }
}
