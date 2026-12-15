use std::{fmt, ops::Range};

use crate::{
    Frame, Rdp, bus,
    rdp::{Footprint, State},
    rdram::Rdram,
    stream::Stream,
};

const BLOCK: usize = 64;
const MAGIC: &[u8; 8] = b"N64RDP04";
const GPU_MAGIC: &[u8; 8] = b"N64GPU05";
pub(crate) const BATCH_RECORD: u32 = 0;
pub(crate) const FIELD_RECORD: u32 = 1;
const MEMORY: u8 = 1;
const WORDS: u8 = 2;
const FIELD: u8 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Memory(Vec<(u32, Vec<u8>)>),
    Words(Vec<u64>),
    Field([u32; 16]),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capture {
    pub rdram: Vec<u8>,
    pub hidden: Vec<u8>,
    pub state: Vec<u64>,
    pub tmem: Vec<u8>,
    pub latches: Vec<u32>,
    pub frame: u32,
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureError {
    Magic,
    Truncated,
    Event(u8),
    Range(u32),
}

impl fmt::Display for CaptureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Magic => write!(formatter, "not an RDP capture"),
            Self::Truncated => write!(formatter, "truncated RDP capture"),
            Self::Event(tag) => write!(formatter, "unknown capture event {tag}"),
            Self::Range(start) => write!(formatter, "memory at {start:#x} outside RDRAM"),
        }
    }
}

impl std::error::Error for CaptureError {}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], CaptureError> {
        if self.bytes.len() < count {
            return Err(CaptureError::Truncated);
        }
        let (taken, rest) = self.bytes.split_at(count);
        self.bytes = rest;
        Ok(taken)
    }

    fn u32(&mut self) -> Result<u32, CaptureError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u64(&mut self) -> Result<u64, CaptureError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn block(&mut self) -> Result<&'a [u8], CaptureError> {
        let length = self.u32()? as usize;
        self.take(length)
    }
}

pub(crate) fn put_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn put_block(bytes: &mut Vec<u8>, block: &[u8]) {
    put_u32(bytes, block.len() as u32);
    bytes.extend_from_slice(block);
}

impl Capture {
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        put_block(&mut bytes, &self.rdram);
        put_block(&mut bytes, &self.hidden);
        put_u32(&mut bytes, self.state.len() as u32);
        self.state
            .iter()
            .for_each(|word| bytes.extend_from_slice(&word.to_le_bytes()));
        put_block(&mut bytes, &self.tmem);
        put_u32(&mut bytes, self.latches.len() as u32);
        self.latches
            .iter()
            .for_each(|latch| put_u32(&mut bytes, *latch));
        put_u32(&mut bytes, self.frame);
        for event in &self.events {
            match event {
                Event::Memory(runs) => {
                    bytes.push(MEMORY);
                    put_u32(&mut bytes, runs.len() as u32);
                    for (start, data) in runs {
                        put_u32(&mut bytes, *start);
                        put_block(&mut bytes, data);
                    }
                }
                Event::Words(words) => {
                    bytes.push(WORDS);
                    put_u32(&mut bytes, words.len() as u32);
                    words
                        .iter()
                        .for_each(|word| bytes.extend_from_slice(&word.to_le_bytes()));
                }
                Event::Field(registers) => {
                    bytes.push(FIELD);
                    registers
                        .iter()
                        .for_each(|register| put_u32(&mut bytes, *register));
                }
            }
        }
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, CaptureError> {
        let mut reader = Reader { bytes };
        if reader.take(MAGIC.len()).ok() != Some(MAGIC) {
            return Err(CaptureError::Magic);
        }
        let rdram = reader.block()?.to_vec();
        let hidden = reader.block()?.to_vec();
        let count = reader.u32()?;
        let state = (0..count).map(|_| reader.u64()).collect::<Result<_, _>>()?;
        let tmem = reader.block()?.to_vec();
        let count = reader.u32()?;
        let latches = (0..count).map(|_| reader.u32()).collect::<Result<_, _>>()?;
        let frame = reader.u32()?;
        let mut events = Vec::new();
        while let Some((&tag, _)) = reader.bytes.split_first() {
            reader.take(1)?;
            events.push(match tag {
                MEMORY => {
                    let count = reader.u32()?;
                    let mut runs = Vec::new();
                    for _ in 0..count {
                        let start = reader.u32()?;
                        let data = reader.block()?;
                        if start as usize + data.len() > rdram.len() {
                            return Err(CaptureError::Range(start));
                        }
                        runs.push((start, data.to_vec()));
                    }
                    Event::Memory(runs)
                }
                WORDS => {
                    let count = reader.u32()?;
                    Event::Words((0..count).map(|_| reader.u64()).collect::<Result<_, _>>()?)
                }
                FIELD => {
                    let mut registers = [0; 16];
                    for register in &mut registers {
                        *register = reader.u32()?;
                    }
                    Event::Field(registers)
                }
                tag => return Err(CaptureError::Event(tag)),
            });
        }
        Ok(Self {
            rdram,
            hidden,
            state,
            tmem,
            latches,
            frame,
            events,
        })
    }

    pub fn fields(&self) -> usize {
        self.events
            .iter()
            .filter(|event| matches!(event, Event::Field(_)))
            .count()
    }

    pub fn replay(&self, mut field: impl FnMut(Option<Frame>)) -> Vec<u8> {
        self.run(false, &mut field).0
    }

    pub fn replay_deferred(&self, mut field: impl FnMut(Option<Frame>)) -> (Vec<u8>, Batches) {
        self.run(true, &mut field)
    }

    pub fn gpu_check(&self) -> (Vec<u8>, usize) {
        let mut rdram = Rdram::new(self.rdram.len());
        rdram.whole_mut().copy_from_slice(&self.rdram);
        let state = State {
            words: self.state.clone(),
            tmem: self.tmem.clone(),
            latches: self.latches.clone(),
            frame: self.frame,
        };
        let executor = Rdp::restore(self.hidden.clone(), &state, rdram.cells());
        let mut recorder = executor.clone();
        recorder.defer();
        let mut bytes = GPU_MAGIC.to_vec();
        put_block(&mut bytes, &self.rdram);
        put_block(&mut bytes, &executor.hidden_bits(self.rdram.len() / 2));
        put_block(&mut bytes, &executor.state().tmem);
        let mut check = GpuCheck {
            rdram,
            recorder,
            executor,
            uploads: Vec::new(),
            bytes,
            passes: 0,
        };
        for event in &self.events {
            match event {
                Event::Memory(runs) => {
                    check.flush();
                    let memory = check.rdram.whole_mut();
                    for (start, data) in runs {
                        let start = *start as usize;
                        memory[start..start + data.len()].copy_from_slice(data);
                    }
                    check.uploads.extend(runs.iter().cloned());
                }
                Event::Words(words) => {
                    for &word in words {
                        check.recorder.push(word, check.rdram.cells());
                    }
                }
                Event::Field(registers) => check.field(*registers),
            }
        }
        check.flush();
        (check.bytes, check.passes)
    }

    pub fn stream(&self) -> Vec<u8> {
        let mut rdram = Rdram::new(self.rdram.len());
        rdram.whole_mut().copy_from_slice(&self.rdram);
        rdram.track();
        rdram.sync(&(0..self.rdram.len()), 0, &mut Vec::new());
        let state = State {
            words: self.state.clone(),
            tmem: self.tmem.clone(),
            latches: self.latches.clone(),
            frame: self.frame,
        };
        let mut rdp = Rdp::restore(self.hidden.clone(), &state, rdram.cells());
        rdp.defer();
        let mut footprint = Footprint::default();
        for &word in &self.state {
            footprint.push(word);
        }
        let mut stream = Stream::default();
        for event in &self.events {
            match event {
                Event::Memory(runs) => {
                    for (start, data) in runs {
                        let start = *start as usize;
                        if let Some(target) = rdram.view_mut(start..start + data.len()) {
                            target.copy_from_slice(data);
                        }
                    }
                }
                Event::Words(words) => {
                    for &word in words {
                        if let Some(effects) = footprint.push(word) {
                            stream.command(&mut rdram, &mut rdp, &effects);
                        }
                        rdp.push(word, rdram.cells());
                    }
                }
                Event::Field(registers) => {
                    let scan = bus::scan_of(*registers).map(|scan| (scan.range(), scan.words()));
                    stream.end_field(&mut rdram, &mut rdp, scan);
                }
            }
        }
        stream.close(&rdp.take_batch());
        stream.take()
    }

    fn run(&self, deferred: bool, field: &mut dyn FnMut(Option<Frame>)) -> (Vec<u8>, Batches) {
        let mut rdram = Rdram::new(self.rdram.len());
        rdram.whole_mut().copy_from_slice(&self.rdram);
        let state = State {
            words: self.state.clone(),
            tmem: self.tmem.clone(),
            latches: self.latches.clone(),
            frame: self.frame,
        };
        let mut rdp = Rdp::restore(self.hidden.clone(), &state, rdram.cells());
        let mut executor = rdp.clone();
        if deferred {
            rdp.defer();
        }
        let mut batches = Batches::default();
        let mut flush = |rdp: &mut Rdp, rdram: &Rdram| {
            let batch = rdp.take_batch();
            if !batch.is_empty() {
                batches.count += 1;
                batches.draws += batch.draws();
                batches.states += batch.states.len();
                batches.loads += batch.ops.len() - batch.draws();
                executor.execute(&batch, rdram.cells());
            }
        };
        for event in &self.events {
            match event {
                Event::Memory(runs) => {
                    flush(&mut rdp, &rdram);
                    let memory = rdram.whole_mut();
                    for (start, data) in runs {
                        let start = *start as usize;
                        memory[start..start + data.len()].copy_from_slice(data);
                    }
                }
                Event::Words(words) => {
                    for &word in words {
                        rdp.push(word, rdram.cells());
                    }
                }
                Event::Field(registers) => {
                    flush(&mut rdp, &rdram);
                    field(bus::frame_of(*registers, &rdram));
                }
            }
        }
        flush(&mut rdp, &rdram);
        (rdram.whole().to_vec(), batches)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Batches {
    pub count: usize,
    pub draws: usize,
    pub states: usize,
    pub loads: usize,
}

fn differences(before: &[u8], after: &[u8], base: usize) -> Vec<(u32, Vec<u8>)> {
    let mut runs: Vec<(u32, Vec<u8>)> = Vec::new();
    for (index, (old, new)) in before.chunks(BLOCK).zip(after.chunks(BLOCK)).enumerate() {
        if old == new {
            continue;
        }
        let offset = base + index * BLOCK;
        match runs.last_mut() {
            Some((first, data)) if *first as usize + data.len() == offset => {
                data.extend_from_slice(new);
            }
            _ => runs.push((offset as u32, new.to_vec())),
        }
    }
    runs
}

fn fnv(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811C_9DC5, |hash, &byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

pub(crate) fn put_runs(bytes: &mut Vec<u8>, runs: &[(u32, Vec<u8>)]) {
    put_u32(bytes, runs.len() as u32);
    for (start, data) in runs {
        put_u32(bytes, *start);
        put_block(bytes, data);
    }
}

pub(crate) fn put_words(bytes: &mut Vec<u8>, words: &[u32]) {
    put_u32(bytes, words.len() as u32);
    words.iter().for_each(|word| put_u32(bytes, *word));
}

struct GpuCheck {
    rdram: Rdram,
    recorder: Rdp,
    executor: Rdp,
    uploads: Vec<(u32, Vec<u8>)>,
    bytes: Vec<u8>,
    passes: usize,
}

impl GpuCheck {
    fn flush(&mut self) {
        let batch = self.recorder.take_batch();
        if batch.is_empty() {
            return;
        }
        let halves = self.rdram.len() / 2;
        let before = self.rdram.whole().to_vec();
        let hidden = self.executor.hidden_bits(halves);
        self.executor.execute(&batch, self.rdram.cells());
        let after = self.rdram.whole();
        let hidden_after = self.executor.hidden_bits(halves);
        let encoded = batch.encode();
        put_u32(&mut self.bytes, BATCH_RECORD);
        put_runs(&mut self.bytes, &std::mem::take(&mut self.uploads));
        for words in [
            &encoded.states,
            &encoded.draws,
            &encoded.passes,
            &encoded.loads,
            &encoded.segments,
            &encoded.bins,
        ] {
            put_words(&mut self.bytes, words);
        }
        put_runs(&mut self.bytes, &differences(&before, after, 0));
        put_runs(&mut self.bytes, &differences(&hidden, &hidden_after, 0));
        put_u32(&mut self.bytes, fnv(after));
        put_u32(&mut self.bytes, fnv(&hidden_after));
        put_block(&mut self.bytes, &self.executor.state().tmem);
        self.passes += 1;
    }

    fn field(&mut self, registers: [u32; 16]) {
        self.flush();
        put_u32(&mut self.bytes, FIELD_RECORD);
        let words = bus::scan_of(registers).map_or([0; 9], |scan| scan.words());
        words
            .iter()
            .for_each(|word| put_u32(&mut self.bytes, *word));
        let pixels =
            bus::frame_of(registers, &self.rdram).map_or_else(Vec::new, |frame| frame.pixels);
        put_u32(&mut self.bytes, fnv(&pixels));
    }
}

pub(crate) struct Recorder {
    shadow: Vec<u8>,
    capture: Capture,
}

impl Recorder {
    pub(crate) fn new(rdram: &[u8], hidden: &[u8], state: State) -> Self {
        Self {
            shadow: rdram.to_vec(),
            capture: Capture {
                rdram: rdram.to_vec(),
                hidden: hidden.to_vec(),
                state: state.words,
                tmem: state.tmem,
                latches: state.latches,
                frame: state.frame,
                events: Vec::new(),
            },
        }
    }

    pub(crate) fn sync(&mut self, rdram: &[u8], range: Range<usize>) {
        let end = range
            .end
            .min(rdram.len())
            .next_multiple_of(BLOCK)
            .min(rdram.len());
        let start = (range.start / BLOCK * BLOCK).min(end);
        let mut runs: Vec<(u32, Vec<u8>)> = Vec::new();
        for offset in (start..end).step_by(BLOCK) {
            let block = offset..(offset + BLOCK).min(end);
            if rdram[block.clone()] == self.shadow[block.clone()] {
                continue;
            }
            self.shadow[block.clone()].copy_from_slice(&rdram[block.clone()]);
            match runs.last_mut() {
                Some((first, data)) if *first as usize + data.len() == offset => {
                    data.extend_from_slice(&rdram[block]);
                }
                _ => runs.push((offset as u32, rdram[block].to_vec())),
            }
        }
        if !runs.is_empty() {
            self.capture.events.push(Event::Memory(runs));
        }
    }

    pub(crate) fn written(&mut self, rdram: &[u8], range: Range<usize>) {
        let end = range.end.min(rdram.len());
        let start = range.start.min(end);
        self.shadow[start..end].copy_from_slice(&rdram[start..end]);
    }

    pub(crate) fn word(&mut self, word: u64) {
        match self.capture.events.last_mut() {
            Some(Event::Words(words)) => words.push(word),
            _ => self.capture.events.push(Event::Words(vec![word])),
        }
    }

    pub(crate) fn field(&mut self, rdram: &[u8], registers: [u32; 16], scan: Option<Range<usize>>) {
        if let Some(scan) = scan {
            self.sync(rdram, scan);
        }
        self.capture.events.push(Event::Field(registers));
    }

    pub(crate) fn finish(self) -> Capture {
        self.capture
    }
}

#[cfg(test)]
mod tests;
