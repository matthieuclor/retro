mod translate;

pub use translate::PC_MASK;

use std::{
    collections::HashMap,
    hash::{BuildHasherDefault, DefaultHasher, Hasher},
};

use translate::{Region, WORDS, translate};

use super::Engine;

#[cfg(not(test))]
const THRESHOLD: u8 = 4;
#[cfg(test)]
const THRESHOLD: u8 = 2;
#[cfg(not(test))]
const MAX_PROGRAMS: usize = 256;
#[cfg(test)]
const MAX_PROGRAMS: usize = 2;
const EMPTY: u32 = 0;
const INSIDE: u32 = 1;
const REJECTED: u32 = u32::MAX;
const ENTRY_BITS: u32 = 8;
const ENTRY_MASK: u32 = (1 << ENTRY_BITS) - 1;

type Fixed = BuildHasherDefault<DefaultHasher>;
type Entries = Vec<(u32, u8)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Compiled {
    pub function: u32,
    pub entry: u32,
    pub length: u8,
}

struct Program {
    imem: Vec<u8>,
    slots: Vec<u32>,
    lengths: Vec<u8>,
    hits: Vec<u8>,
}

impl Program {
    fn new(imem: &[u8]) -> Self {
        Self {
            imem: imem.to_vec(),
            slots: vec![EMPTY; WORDS],
            lengths: vec![0; WORDS],
            hits: vec![0; WORDS],
        }
    }

    fn install(&mut self, function: u32, entries: &Entries) {
        for &(block, length) in entries {
            for index in 1..u32::from(length) {
                let slot = ((block >> 2) + index) as usize % WORDS;
                if self.slots[slot] == EMPTY {
                    self.slots[slot] = INSIDE;
                }
            }
        }
        for (entry, &(block, length)) in entries.iter().enumerate() {
            let slot = (block >> 2) as usize;
            self.slots[slot] = (function << ENTRY_BITS) | entry as u32;
            self.lengths[slot] = length;
        }
    }
}

#[derive(Default)]
pub(crate) struct Code {
    programs: Vec<Program>,
    hashes: HashMap<u64, Vec<usize>, Fixed>,
    current: Option<usize>,
    known: HashMap<Vec<u32>, Option<(u32, Entries)>, Fixed>,
}

impl Code {
    pub fn select(&mut self, written: u64, imem: &[u8]) {
        if written == 0 && self.current.is_some() {
            return;
        }
        let mut hasher = DefaultHasher::new();
        hasher.write(imem);
        let hash = hasher.finish();
        let programs = &self.programs;
        let found = self.hashes.get(&hash).and_then(|indices| {
            indices
                .iter()
                .copied()
                .find(|&index| programs[index].imem == imem)
        });
        let index = found.unwrap_or_else(|| {
            if self.programs.len() == MAX_PROGRAMS {
                self.programs.clear();
                self.hashes.clear();
            }
            self.programs.push(Program::new(imem));
            let index = self.programs.len() - 1;
            self.hashes.entry(hash).or_default().push(index);
            index
        });
        self.current = Some(index);
    }

    pub fn lookup(&mut self, pc: u32, engine: &mut dyn Engine) -> Option<Compiled> {
        let index = self.current?;
        let slot = (pc >> 2) as usize;
        let program = &mut self.programs[index];
        match program.slots[slot] {
            EMPTY => {
                let hits = &mut program.hits[slot];
                *hits = hits.saturating_add(1);
                if *hits < THRESHOLD {
                    return None;
                }
                self.compile(index, pc, engine);
            }
            INSIDE | REJECTED => return None,
            _ => {}
        }
        let program = &self.programs[index];
        let value = program.slots[slot];
        (value != REJECTED).then(|| Compiled {
            function: value >> ENTRY_BITS,
            entry: value & ENTRY_MASK,
            length: program.lengths[slot],
        })
    }

    fn compile(&mut self, index: usize, pc: u32, engine: &mut dyn Engine) {
        let program = &mut self.programs[index];
        let Some(region) = Region::discover(pc, &program.imem) else {
            program.slots[(pc >> 2) as usize] = REJECTED;
            return;
        };
        let shared = engine.shares_memory();
        let compiled = self.known.entry(region.key()).or_insert_with(|| {
            let function = engine.compile(&translate(&region, shared))?;
            Some((function, region.entries()))
        });
        match compiled {
            Some((function, entries)) => program.install(*function, entries),
            None => program.slots[(pc >> 2) as usize] = REJECTED,
        }
    }

    pub fn release(&mut self, engine: &mut dyn Engine) {
        for (function, _) in self.known.drain().filter_map(|(_, compiled)| compiled) {
            engine.release(function);
        }
    }
}

#[cfg(test)]
mod tests;
