use super::wasm::{Function, INTERNAL_SHAPE, Op, Value};
use crate::{
    Instruction,
    bus::CODE_PAGE_SHIFT,
    cpu::{
        CREATE_DIRTY, DATA_CACHE, DATA_CACHE_OFFSET, DATA_MISS, DELAY_SLOT_OFFSET, DIRTY,
        FCSR_OFFSET, FILL_OR_WRITEBACK_INVALIDATE, FLOAT_STATUS, FLOAT_USABLE, FPR_OFFSET,
        FULL_FLOAT, GPR_OFFSET, HI_OFFSET, HIT_INVALIDATE, HIT_WRITEBACK, INDEX_INVALIDATE,
        INDEX_STORE_TAG, INSTRUCTION_CACHE_OFFSET, INSTRUCTION_LINE, INSTRUCTION_MISS, LO_OFFSET,
        NEXT_PC_OFFSET, PAGE_FRAME, PAGE_SHIFT as TLB_PAGE_SHIFT, PAGE_SLOTS, PAGE_VALID,
        PAGE_WRITABLE, PAGES_OFFSET, PC_OFFSET, STATUS_OFFSET, STATUS_REGISTER,
        UNCACHED_DOUBLEWORD, UNCACHED_SEGMENT, UNCACHED_WORD, UNCACHED_WRITE, VALID, WRITEBACK,
    },
    rdram::PAGE_SHIFT,
};

const CPU: u32 = 0;
const RDRAM: u32 = 1;
const CODE: u32 = 2;
const DIRECTORY: u32 = 3;
const FUNCTIONS: u32 = 4;
const BUDGET: u32 = 5;
const ENTRY: u32 = 6;
const FENCES: u32 = 7;
const FENCE_BYTES: u32 = 8;
const ADDRESS: u32 = 1;
const MODE: u32 = 2;
const STORE_MODE: u32 = 8;
const UNMAPPED: i32 = -1;
const CHAIN_LEVEL: u32 = 1;
const DISPATCH_LEVEL: u32 = 2;
const MAX_BLOCKS: usize = 64;
const BLOCK_INSTRUCTIONS: usize = 64;
const PAGE_MASK: u64 = (1 << CODE_PAGE_SHIFT) - 1;
const SEGMENT_TO_HALF: i32 = 17;
const HALF: i32 = 0x1000;
const SLOT_BYTES: i32 = 0xFFC;
const LINK: usize = 31;
const HI: usize = 32;
const LO: usize = 33;
const REGISTERS: usize = 34;
const CONDITION_BIT: i32 = 23;
const DIRECT: u32 = 0x8000_0000;
const SEGMENT_MASK: u32 = 0xC000_0000;
const DIRECT_MASK: u32 = 0x1FFF_FFFF;
const LOW_BYTES: i32 = 0x00FF_00FF;
const HIGH_BYTES: i32 = 0xFF00_FF00_u32 as i32;
const SEGMENT_BITS: i32 = 0xE000_0000_u32 as i32;
const INSTRUCTION_INDEX_MASK: u64 = 0x1FF;
const DATA_SLOT_MASK: i32 = 0x7FC;
const DATA_LINE_MASK: i32 = !0xF;

pub const ENTRY_BITS: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pc {
    Fixed(u64),
    Target,
    Choice(u64, u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Exit {
    pc: Pc,
    next: Pc,
    delay: bool,
    executed: u32,
}

impl Exit {
    fn at(pc: u64, executed: u32) -> Self {
        Self {
            pc: Pc::Fixed(pc),
            next: Pc::Fixed(pc.wrapping_add(4)),
            delay: false,
            executed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operand {
    Register(usize),
    Immediate(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Condition {
    Always,
    Equal(usize, usize),
    NotEqual(usize, usize),
    LessOrEqualZero(usize),
    GreaterThanZero(usize),
    LessThanZero(usize),
    GreaterOrEqualZero(usize),
    Float(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Destination {
    Fixed(u64),
    Register(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Control {
    condition: Condition,
    destination: Destination,
    link: usize,
    likely: bool,
}

fn control(i: Instruction, pc: u64, float: bool) -> Option<Control> {
    let slot = pc.wrapping_add(4);
    let branch = Destination::Fixed(slot.wrapping_add(i.signed_immediate() << 2));
    let (rs, rt) = (i.rs(), i.rt());
    let (condition, destination, link, likely) = match (i.opcode(), i.funct(), rt) {
        (0x00, 0x08, _) => (Condition::Always, Destination::Register(rs), 0, false),
        (0x00, 0x09, _) => (Condition::Always, Destination::Register(rs), i.rd(), false),
        (0x01, _, 0x00..=0x03 | 0x10..=0x13) => {
            let condition = if rt & 1 == 0 {
                Condition::LessThanZero(rs)
            } else {
                Condition::GreaterOrEqualZero(rs)
            };
            let link = if rt & 0x10 != 0 { LINK } else { 0 };
            (condition, branch, link, rt & 2 != 0)
        }
        (opcode @ (0x02 | 0x03), _, _) => {
            let target = (slot & 0xFFFF_FFFF_F000_0000) | i.target();
            let link = if opcode == 0x03 { LINK } else { 0 };
            (Condition::Always, Destination::Fixed(target), link, false)
        }
        (opcode @ (0x04..=0x07 | 0x14..=0x17), _, _) => {
            let condition = match opcode & 3 {
                0 => Condition::Equal(rs, rt),
                1 => Condition::NotEqual(rs, rt),
                2 => Condition::LessOrEqualZero(rs),
                _ => Condition::GreaterThanZero(rs),
            };
            (condition, branch, 0, opcode >= 0x14)
        }
        (0x11, _, _) if float && rs == 0x08 => {
            (Condition::Float(rt & 1 != 0), branch, 0, rt & 2 != 0)
        }
        _ => return None,
    };
    (destination != Destination::Fixed(pc)).then_some(Control {
        condition,
        destination,
        link,
        likely,
    })
}

fn floating(word: u32) -> bool {
    matches!(word >> 26, 0x11 | 0x31 | 0x35 | 0x39 | 0x3D)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Block {
    pc: u64,
    plain: usize,
    jump: Option<Control>,
}

impl Block {
    fn length(&self) -> usize {
        self.plain + if self.jump.is_some() { 2 } else { 0 }
    }

    fn successors(&self) -> Vec<u64> {
        let end = self.pc.wrapping_add(4 * self.plain as u64);
        let Some(jump) = self.jump else {
            return vec![end];
        };
        let mut successors = Vec::new();
        if let Destination::Fixed(target) = jump.destination {
            successors.push(target);
        }
        if jump.condition != Condition::Always || jump.link != 0 {
            successors.push(end.wrapping_add(8));
        }
        successors
    }
}

struct Region<'a> {
    page: &'a [u32],
    base: u64,
    blocks: Vec<Block>,
}

impl<'a> Region<'a> {
    fn discover(
        start: u64,
        page: &'a [u32],
        ram_size: u32,
        float: Option<bool>,
        compiled: impl Fn(u64) -> bool,
    ) -> Option<Self> {
        let base = start & !PAGE_MASK;
        let mut region = Self {
            page,
            base,
            blocks: Vec::new(),
        };
        let (mut pending, mut refused) = (vec![start], Vec::new());
        while let Some(pc) = pending.pop() {
            let known = region.blocks.iter().any(|block| block.pc == pc) || refused.contains(&pc);
            let elsewhere = pc != start && compiled(pc);
            if known || elsewhere || region.blocks.len() == MAX_BLOCKS || pc & !PAGE_MASK != base {
                continue;
            }
            match region.scan(pc, ram_size, float) {
                Some(block) => {
                    pending.extend(block.successors());
                    region.blocks.push(block);
                }
                None => refused.push(pc),
            }
        }
        (!region.blocks.is_empty()).then_some(region)
    }

    fn scan(&self, pc: u64, ram_size: u32, float: Option<bool>) -> Option<Block> {
        let words = &self.page[((pc - self.base) / 4) as usize..];
        let mut scratch = Translator::new(ram_size, float);
        let plain = words
            .iter()
            .take(BLOCK_INSTRUCTIONS)
            .take_while(|&&word| scratch.plain(Instruction(word), Exit::at(pc, 0)).is_some())
            .count();
        let branch_pc = pc.wrapping_add(4 * plain as u64);
        let jump = words
            .get(plain + 1)
            .and_then(|_| control(Instruction(words[plain]), branch_pc, float.is_some()));
        (plain > 0 || jump.is_some()).then_some(Block { pc, plain, jump })
    }

    fn word(&self, pc: u64) -> u32 {
        self.page[((pc - self.base) / 4) as usize]
    }

    fn weight(&self, block: &Block) -> u32 {
        let length = block.length() as u64;
        let fetch = if block.pc as u32 & SEGMENT_BITS as u32 == UNCACHED_SEGMENT {
            UNCACHED_WORD * length
        } else {
            0
        };
        (length + fetch) as u32
    }

    fn floating(&self) -> bool {
        self.blocks.iter().any(|block| {
            (0..block.length() as u64).any(|index| floating(self.word(block.pc + 4 * index)))
        })
    }
}

pub struct Translation {
    pub module: Vec<u8>,
    pub entries: Vec<(u64, u32)>,
}

pub struct Origin {
    pub physical: u32,
    pub tlb: bool,
}

pub fn translate(
    start: u64,
    origin: Origin,
    page: &[u32],
    ram_size: u32,
    float: Option<bool>,
    shared: bool,
    compiled: impl Fn(u64) -> bool,
) -> Option<Translation> {
    let region = Region::discover(start, page, ram_size, float, compiled)?;
    let guard = float
        .filter(|_| region.floating())
        .map(|full| FLOAT_USABLE | if full { FULL_FLOAT } else { 0 });
    let offset = origin.physical.wrapping_sub(start as u32);
    let mut first = Translator::new(ram_size, float);
    first.offset = offset;
    first.tlb = origin.tlb;
    first.emit(&region, guard)?;
    let mut translator = Translator::new(ram_size, float);
    translator.offset = offset;
    translator.tlb = origin.tlb;
    translator.load = first.touched;
    translator.flush = first.written;
    translator.emit(&region, guard)?;
    Some(Translation {
        module: translator.function.module(
            shared,
            translator.mapped.then(|| mapping(ram_size - 1)).as_ref(),
        ),
        entries: region
            .blocks
            .iter()
            .map(|block| (block.pc, region.weight(block)))
            .collect(),
    })
}

fn mapping(ram_mask: u32) -> Function {
    let mut function = Function::new(INTERNAL_SHAPE);
    let [slot, frame] = [0; 2].map(|_| function.local(Value::I32));
    let unmapped = [Op::If, Op::I32Const(UNMAPPED), Op::Return, Op::End];
    let index_mask = ((PAGE_SLOTS - 1) * 8) as i32;
    let ops = [
        &[
            Op::LocalGet(ADDRESS),
            Op::LocalGet(MODE),
            Op::I32Const(STORE_MODE as i32 - 1),
            Op::I32And,
            Op::I32And,
        ][..],
        &unmapped,
        &[
            Op::LocalGet(CPU),
            Op::LocalGet(ADDRESS),
            Op::I32Const(TLB_PAGE_SHIFT as i32 - 3),
            Op::I32ShrU,
            Op::I32Const(index_mask),
            Op::I32And,
            Op::I32Add,
            Op::LocalTee(slot),
            Op::I32Load(PAGES_OFFSET),
            Op::LocalGet(ADDRESS),
            Op::I32Const(PAGE_FRAME as i32),
            Op::I32And,
            Op::I32Const(PAGE_VALID as i32),
            Op::I32Or,
            Op::I32Ne,
        ],
        &unmapped,
        &[
            Op::LocalGet(slot),
            Op::I32Load(PAGES_OFFSET + 4),
            Op::LocalTee(frame),
            Op::I32Const(PAGE_WRITABLE as i32),
            Op::I32And,
            Op::I32Eqz,
            Op::LocalGet(MODE),
            Op::I32Const(STORE_MODE as i32),
            Op::I32And,
            Op::I32Const(0),
            Op::I32Ne,
            Op::I32And,
        ],
        &unmapped,
        &[
            Op::LocalGet(frame),
            Op::I32Const(PAGE_FRAME as i32),
            Op::I32And,
            Op::LocalGet(ADDRESS),
            Op::I32Const(!PAGE_FRAME as i32),
            Op::I32And,
            Op::I32Or,
            Op::LocalTee(ADDRESS),
            Op::I32Const(!ram_mask as i32),
            Op::I32And,
        ],
        &unmapped,
        &[Op::LocalGet(ADDRESS)],
    ];
    for op in ops.concat() {
        function.emit(op);
    }
    function
}

struct Translator {
    function: Function,
    ram_mask: u32,
    offset: u32,
    tlb: bool,
    mapped: bool,
    float: Option<bool>,
    blocks: Vec<u64>,
    current: usize,
    registers: [Option<u32>; REGISTERS],
    touched: u64,
    written: u64,
    load: u64,
    flush: u64,
    left32: u32,
    right32: u32,
    swap: u32,
    left64: u32,
    right64: u32,
    result: u32,
    condition: u32,
    target: u32,
    next: u32,
    settled: u32,
    slot: u32,
    tag: u32,
    line: u32,
    remaining: u32,
    length: i32,
    merged: Option<(u32, Exit)>,
}

impl Translator {
    fn new(ram_size: u32, float: Option<bool>) -> Self {
        let mut function = Function::default();
        let [left32, right32, swap, condition, slot, tag, line, remaining] =
            [0; 8].map(|_| function.local(Value::I32));
        let [left64, right64, result, target, next, settled] =
            [0; 6].map(|_| function.local(Value::I64));
        Self {
            function,
            ram_mask: ram_size - 1,
            offset: 0,
            tlb: false,
            mapped: false,
            float,
            blocks: Vec::new(),
            current: 0,
            registers: [None; REGISTERS],
            touched: 0,
            written: 0,
            load: 0,
            flush: 0,
            left32,
            right32,
            swap,
            left64,
            right64,
            result,
            condition,
            target,
            next,
            settled,
            slot,
            tag,
            line,
            remaining,
            length: 0,
            merged: None,
        }
    }

    fn ops(&mut self, ops: &[Op]) -> &mut Self {
        for &op in ops {
            self.function.emit(op);
        }
        self
    }

    fn emit(&mut self, region: &Region<'_>, guard: Option<u64>) -> Option<()> {
        self.blocks = region.blocks.iter().map(|block| block.pc).collect();
        self.ops(&[
            Op::LocalGet(FENCES),
            Op::I64Load(0),
            Op::LocalSet(self.settled),
        ]);
        if let Some(expected) = guard {
            self.ops(&[
                Op::LocalGet(CPU),
                Op::I64Load(STATUS_OFFSET),
                Op::I64Const(FLOAT_STATUS as i64),
                Op::I64And,
                Op::I64Const(expected as i64),
                Op::I64Ne,
                Op::If,
                Op::LocalGet(BUDGET),
                Op::Return,
                Op::End,
            ]);
        }
        for register in registers(self.load) {
            let local = self.local(register);
            self.ops(&[
                Op::LocalGet(CPU),
                Op::I64Load(offset(register)),
                Op::LocalSet(local),
            ]);
        }
        self.ops(&[Op::Block, Op::Loop]);
        for _ in &region.blocks {
            self.ops(&[Op::Block]);
        }
        self.ops(&[Op::LocalGet(ENTRY), Op::BrTable(region.blocks.len() as u32)]);
        for (index, block) in region.blocks.iter().enumerate() {
            self.ops(&[Op::End]);
            self.current = index;
            self.block(region, block)?;
        }
        self.ops(&[Op::End, Op::End]);
        self.epilogue();
        Some(())
    }

    fn block(&mut self, region: &Region<'_>, block: &Block) -> Option<()> {
        self.ops(&[
            Op::LocalGet(BUDGET),
            Op::I32Const(region.weight(block) as i32),
            Op::I32LtS,
            Op::If,
        ]);
        self.exit(Exit::at(block.pc, 0));
        self.ops(&[Op::End]);
        self.length = region.weight(block) as i32;
        for index in 0..block.plain {
            let here = block.pc.wrapping_add(4 * index as u64);
            let exit = Exit::at(here, index as u32);
            self.fetch(here, index == 0, exit);
            self.plain(Instruction(region.word(here)), exit)?;
        }
        let branch_pc = block.pc.wrapping_add(4 * block.plain as u64);
        match block.jump {
            Some(jump) => {
                self.fetch(
                    branch_pc,
                    block.plain == 0,
                    Exit::at(branch_pc, block.plain as u32),
                );
                let slot = region.word(branch_pc.wrapping_add(4));
                self.jump(jump, branch_pc, slot, block.plain as u32);
            }
            None => self.transition(Pc::Fixed(branch_pc), block.plain as u32, true),
        }
        Some(())
    }

    fn fetch(&mut self, pc: u64, first: bool, exit: Exit) {
        if pc as u32 & SEGMENT_BITS as u32 == UNCACHED_SEGMENT {
            self.spend(UNCACHED_WORD as u32);
            return;
        }
        let line = u64::from(INSTRUCTION_LINE);
        if !first && !pc.is_multiple_of(line) {
            return;
        }
        let address = ((pc & !(line - 1)) as u32).wrapping_add(self.offset);
        let offset = INSTRUCTION_CACHE_OFFSET + 4 * ((pc / line) & INSTRUCTION_INDEX_MASK) as u32;
        let tag = (address & DIRECT_MASK | VALID) as i32;
        self.ops(&[
            Op::LocalGet(CPU),
            Op::I32Load(offset),
            Op::I32Const(tag),
            Op::I32Ne,
            Op::If,
            Op::LocalGet(BUDGET),
            Op::I32Const(INSTRUCTION_MISS as i32),
            Op::I32Sub,
        ]);
        self.affordable(exit);
        self.ops(&[
            Op::LocalGet(CPU),
            Op::I32Const(tag),
            Op::I32Store(offset),
            Op::End,
        ]);
    }

    fn affordable(&mut self, exit: Exit) {
        let remaining = self.remaining;
        self.ops(&[
            Op::LocalTee(remaining),
            Op::I32Const(self.length),
            Op::I32LtS,
        ]);
        self.bail_if(exit);
        self.ops(&[Op::LocalGet(remaining), Op::LocalSet(BUDGET)]);
    }

    fn epilogue(&mut self) {
        self.flush();
        let mask = SEGMENT_MASK | (DIRECT_MASK & !self.ram_mask) | 3;
        let (word, function) = (self.left32, self.right32);
        self.ops(&[
            Op::LocalGet(CPU),
            Op::LocalGet(self.next),
            Op::I64Store(PC_OFFSET),
            Op::LocalGet(CPU),
            Op::LocalGet(self.next),
            Op::I64Const(4),
            Op::I64Add,
            Op::I64Store(NEXT_PC_OFFSET),
            Op::LocalGet(CPU),
            Op::I32Const(0),
            Op::I32Store8(DELAY_SLOT_OFFSET),
            Op::Block,
            Op::LocalGet(self.next),
            Op::I32WrapI64,
            Op::LocalTee(word),
            Op::I64ExtendI32S,
            Op::LocalGet(self.next),
            Op::I64Ne,
            Op::LocalGet(word),
            Op::I32Const(mask as i32),
            Op::I32And,
            Op::I32Const(DIRECT as i32),
            Op::I32Ne,
            Op::I32Or,
            Op::BrIf(0),
            Op::LocalGet(FUNCTIONS),
            Op::LocalGet(DIRECTORY),
            Op::LocalGet(word),
            Op::I32Const(self.ram_mask as i32),
            Op::I32And,
            Op::I32Const(CODE_PAGE_SHIFT as i32),
            Op::I32ShrU,
            Op::I32Const(2),
            Op::I32Shl,
            Op::I32Add,
            Op::I32Load(0),
            Op::I32Add,
            Op::LocalGet(word),
            Op::I32Const(SEGMENT_TO_HALF),
            Op::I32ShrU,
            Op::I32Const(HALF),
            Op::I32And,
            Op::I32Add,
            Op::LocalGet(word),
            Op::I32Const(SLOT_BYTES),
            Op::I32And,
            Op::I32Add,
            Op::I32Load(0),
            Op::LocalTee(function),
            Op::I32Const(1),
            Op::I32Add,
            Op::I32Const(2),
            Op::I32LtU,
            Op::BrIf(0),
            Op::LocalGet(CPU),
            Op::LocalGet(RDRAM),
            Op::LocalGet(CODE),
            Op::LocalGet(DIRECTORY),
            Op::LocalGet(FUNCTIONS),
            Op::LocalGet(BUDGET),
            Op::LocalGet(function),
            Op::I32Const((1 << ENTRY_BITS) - 1),
            Op::I32And,
            Op::LocalGet(FENCES),
            Op::LocalGet(function),
            Op::I32Const(ENTRY_BITS as i32),
            Op::I32ShrU,
            Op::ReturnCallIndirect,
            Op::End,
            Op::LocalGet(BUDGET),
        ]);
    }

    fn exit(&mut self, exit: Exit) {
        self.flush();
        self.ops(&[Op::LocalGet(CPU)]);
        self.pc(exit.pc);
        self.ops(&[Op::I64Store(PC_OFFSET), Op::LocalGet(CPU)]);
        self.pc(exit.next);
        self.ops(&[
            Op::I64Store(NEXT_PC_OFFSET),
            Op::LocalGet(CPU),
            Op::I32Const(i32::from(exit.delay)),
            Op::I32Store8(DELAY_SLOT_OFFSET),
            Op::LocalGet(BUDGET),
            Op::I32Const(exit.executed as i32),
            Op::I32Sub,
            Op::Return,
        ]);
    }

    fn flush(&mut self) {
        for register in registers(self.flush) {
            let local = self.local(register);
            self.ops(&[
                Op::LocalGet(CPU),
                Op::LocalGet(local),
                Op::I64Store(offset(register)),
            ]);
        }
    }

    fn transition(&mut self, pc: Pc, executed: u32, tail: bool) {
        match pc {
            Pc::Choice(taken, skipped) => {
                self.ops(&[Op::LocalGet(self.condition), Op::If]);
                self.transition(Pc::Fixed(taken), executed, false);
                self.ops(&[Op::End]);
                self.transition(Pc::Fixed(skipped), executed, tail);
            }
            Pc::Fixed(target) => match self.blocks.iter().position(|&pc| pc == target) {
                Some(index) => {
                    self.spend(executed);
                    if !tail || index != self.current + 1 {
                        let depth = self.function.depth() - DISPATCH_LEVEL;
                        self.ops(&[
                            Op::I32Const(index as i32),
                            Op::LocalSet(ENTRY),
                            Op::Br(depth),
                        ]);
                    }
                }
                None => self.chain(pc, executed),
            },
            Pc::Target => self.chain(pc, executed),
        }
    }

    fn chain(&mut self, pc: Pc, executed: u32) {
        self.pc(pc);
        let (depth, next) = (self.function.depth() - CHAIN_LEVEL, self.next);
        self.spend(executed)
            .ops(&[Op::LocalSet(next), Op::Br(depth)]);
    }

    fn spend(&mut self, executed: u32) -> &mut Self {
        self.ops(&[
            Op::LocalGet(BUDGET),
            Op::I32Const(executed as i32),
            Op::I32Sub,
            Op::LocalSet(BUDGET),
        ])
    }

    fn pc(&mut self, pc: Pc) {
        match pc {
            Pc::Fixed(value) => self.ops(&[Op::I64Const(value as i64)]),
            Pc::Target => self.ops(&[Op::LocalGet(self.target)]),
            Pc::Choice(taken, skipped) => self.ops(&[
                Op::I64Const(taken as i64),
                Op::I64Const(skipped as i64),
                Op::LocalGet(self.condition),
                Op::Select,
            ]),
        };
    }

    fn bail_if(&mut self, exit: Exit) {
        if let Some((depth, merged)) = self.merged
            && merged == exit
        {
            self.ops(&[Op::BrIf(self.function.depth() - depth)]);
            return;
        }
        self.ops(&[Op::If]);
        self.exit(exit);
        self.ops(&[Op::End]);
    }

    fn jump(&mut self, jump: Control, pc: u64, slot: u32, executed: u32) {
        let fallthrough = pc.wrapping_add(8);
        let conditional = jump.condition != Condition::Always;
        self.condition(jump.condition);
        let target = match jump.destination {
            Destination::Fixed(target) => Pc::Fixed(target),
            Destination::Register(register) => {
                let local = self.target;
                self.get(register).ops(&[Op::LocalSet(local)]);
                Pc::Target
            }
        };
        self.set(jump.link, |t| {
            t.ops(&[Op::I64Const(fallthrough as i64)]);
        });
        if jump.likely {
            self.ops(&[Op::LocalGet(self.condition), Op::I32Eqz, Op::If]);
            self.transition(Pc::Fixed(fallthrough), executed + 1, false);
            self.ops(&[Op::End]);
        }
        let taken = match (target, conditional && !jump.likely) {
            (Pc::Fixed(target), true) => Pc::Choice(target, fallthrough),
            (target, _) => target,
        };
        let delay = Exit {
            pc: Pc::Fixed(pc.wrapping_add(4)),
            next: taken,
            delay: true,
            executed: executed + 1,
        };
        self.fetch(pc.wrapping_add(4), false, delay);
        if self.plain(Instruction(slot), delay).is_none() {
            self.exit(delay);
            return;
        }
        self.transition(taken, executed + 2, true);
    }

    fn condition(&mut self, condition: Condition) {
        let local = self.condition;
        let (rs, rt, op) = match condition {
            Condition::Always => {
                self.ops(&[Op::I32Const(1), Op::LocalSet(local)]);
                return;
            }
            Condition::Equal(rs, rt) => (rs, rt, Op::I64Eq),
            Condition::NotEqual(rs, rt) => (rs, rt, Op::I64Ne),
            Condition::LessOrEqualZero(rs) => (rs, 0, Op::I64LeS),
            Condition::GreaterThanZero(rs) => (rs, 0, Op::I64GtS),
            Condition::LessThanZero(rs) => (rs, 0, Op::I64LtS),
            Condition::GreaterOrEqualZero(rs) => (rs, 0, Op::I64GeS),
            Condition::Float(expected) => {
                self.ops(&[
                    Op::LocalGet(CPU),
                    Op::I32Load(FCSR_OFFSET),
                    Op::I32Const(CONDITION_BIT),
                    Op::I32ShrU,
                    Op::I32Const(1),
                    Op::I32And,
                ]);
                if !expected {
                    self.ops(&[Op::I32Eqz]);
                }
                self.ops(&[Op::LocalSet(local)]);
                return;
            }
        };
        self.get(rs).get(rt).ops(&[op, Op::LocalSet(local)]);
    }

    fn local(&mut self, register: usize) -> u32 {
        match self.registers[register] {
            Some(local) => local,
            None => {
                let local = self.function.local(Value::I64);
                self.registers[register] = Some(local);
                local
            }
        }
    }

    fn get(&mut self, register: usize) -> &mut Self {
        if register == 0 {
            return self.ops(&[Op::I64Const(0)]);
        }
        self.touched |= 1 << register;
        let local = self.local(register);
        self.ops(&[Op::LocalGet(local)])
    }

    fn get32(&mut self, register: usize) -> &mut Self {
        self.get(register).ops(&[Op::I32WrapI64])
    }

    fn set(&mut self, register: usize, value: impl FnOnce(&mut Self)) {
        if register == 0 {
            return;
        }
        value(self);
        self.touched |= 1 << register;
        self.written |= 1 << register;
        let local = self.local(register);
        self.ops(&[Op::LocalSet(local)]);
    }

    fn plain(&mut self, i: Instruction, bail: Exit) -> Option<()> {
        let (rs, rt) = (i.rs(), i.rt());
        let immediate = i.immediate() as i64;
        let signed = i.signed_immediate() as i64;
        match i.opcode() {
            0x00 => return self.special(i, bail),
            0x01 => return self.regimm(i, bail),
            0x08 => self.overflow_word(rt, rs, Operand::Immediate(signed), Op::I64Add, bail),
            0x09 => {
                self.set(rt, |t| {
                    t.get32(rs)
                        .ops(&[Op::I32Const(signed as i32), Op::I32Add, Op::I64ExtendI32S]);
                });
            }
            0x0A => self.compare(rt, rs, Op::I64LtS, signed),
            0x0B => self.compare(rt, rs, Op::I64LtU, signed),
            0x0C => self.logical(rt, rs, Op::I64And, immediate),
            0x0D => self.logical(rt, rs, Op::I64Or, immediate),
            0x0E => self.logical(rt, rs, Op::I64Xor, immediate),
            0x0F => self.set(rt, |t| {
                t.ops(&[Op::I64Const(i64::from((immediate as i32) << 16))]);
            }),
            0x10 => return self.cop0(i, bail),
            0x11 => return self.cop1(i, bail),
            0x18 => self.overflow_double(rt, rs, Operand::Immediate(signed), Op::I64Add, bail),
            0x19 => self.logical(rt, rs, Op::I64Add, signed),
            0x20 => self.load(i, 1, bail, &[Op::I32Load8S(0), Op::I64ExtendI32S]),
            0x21 => self.load(i, 2, bail, &[Op::I32Load16U(0)]),
            0x23 => self.load(i, 4, bail, &[Op::I32Load(0)]),
            0x24 => self.load(i, 1, bail, &[Op::I32Load8U(0), Op::I64ExtendI32U]),
            0x25 => self.load(i, 2, bail, &[Op::I32Load16U(0)]),
            0x27 => self.load(i, 4, bail, &[Op::I32Load(0)]),
            0x28 => self.store_memory(i, 1, bail),
            0x29 => self.store_memory(i, 2, bail),
            0x2B => self.store_memory(i, 4, bail),
            0x31 => self.load_float(i, false, bail)?,
            0x35 => self.load_float(i, true, bail)?,
            0x37 => self.load(i, 8, bail, &[Op::I64Load(0)]),
            0x39 => self.store_float(i, false, bail)?,
            0x3D => self.store_float(i, true, bail)?,
            0x2F => return self.cache(i, bail),
            0x3F => self.store_memory(i, 8, bail),
            _ => return None,
        }
        Some(())
    }

    fn cop0(&mut self, i: Instruction, bail: Exit) -> Option<()> {
        let rt = i.rt();
        match (i.rs(), i.rd()) {
            (0x00, STATUS_REGISTER) => self.set(rt, |t| {
                t.ops(&[
                    Op::LocalGet(CPU),
                    Op::I64Load(STATUS_OFFSET),
                    Op::I32WrapI64,
                    Op::I64ExtendI32S,
                ]);
            }),
            (0x01, STATUS_REGISTER) => self.set(rt, |t| {
                t.ops(&[Op::LocalGet(CPU), Op::I64Load(STATUS_OFFSET)]);
            }),
            (0x04 | 0x05, STATUS_REGISTER) => {
                let (Pc::Fixed(pc), false) = (bail.pc, bail.delay) else {
                    return None;
                };
                self.ops(&[Op::LocalGet(CPU)]);
                if i.rs() == 0x04 {
                    self.get32(rt).ops(&[Op::I64ExtendI32S]);
                } else {
                    self.get(rt);
                }
                self.ops(&[Op::I64Store(STATUS_OFFSET)]);
                self.exit(Exit::at(pc.wrapping_add(4), bail.executed + 1));
            }
            _ => return None,
        }
        Some(())
    }

    fn cache(&mut self, i: Instruction, bail: Exit) -> Option<()> {
        let operation = i.rt() as u32;
        if operation & 3 != DATA_CACHE {
            return None;
        }
        let operation = operation >> 2;
        let hit_only = matches!(
            operation,
            HIT_INVALIDATE | FILL_OR_WRITEBACK_INVALIDATE | HIT_WRITEBACK
        );
        let charged = matches!(
            operation,
            INDEX_INVALIDATE | CREATE_DIRTY | FILL_OR_WRITEBACK_INVALIDATE | HIT_WRITEBACK
        );
        if !hit_only && !charged && operation != INDEX_STORE_TAG {
            return Some(());
        }
        let (wide, narrow) = (self.left64, self.left32);
        let (slot, tag, line) = (self.slot, self.tag, self.line);
        self.ops(&[Op::Block, Op::Block]);
        self.merged = Some((self.function.depth(), bail));
        self.get(i.rs()).ops(&[
            Op::I64Const(i.signed_immediate() as i64),
            Op::I64Add,
            Op::LocalTee(wide),
            Op::I32WrapI64,
            Op::LocalTee(narrow),
            Op::I64ExtendI32S,
            Op::LocalGet(wide),
            Op::I64Ne,
        ]);
        self.bail_if(bail);
        self.ops(&[
            Op::LocalGet(narrow),
            Op::I32Const(SEGMENT_MASK as i32),
            Op::I32And,
            Op::I32Const(DIRECT as i32),
            Op::I32Ne,
        ]);
        if self.tlb {
            self.ops(&[
                Op::If,
                Op::LocalGet(CPU),
                Op::LocalGet(narrow),
                Op::I32Const(0),
                Op::CallInternal,
                Op::LocalTee(narrow),
                Op::I32Const(UNMAPPED),
                Op::I32Eq,
            ]);
            self.bail_if(bail);
            self.ops(&[Op::End]);
            self.mapped = true;
        } else {
            self.bail_if(bail);
        }
        self.ops(&[
            Op::LocalGet(CPU),
            Op::LocalGet(wide),
            Op::I32WrapI64,
            Op::I32Const(2),
            Op::I32ShrU,
            Op::I32Const(DATA_SLOT_MASK),
            Op::I32And,
            Op::I32Add,
            Op::LocalTee(slot),
            Op::I32Load(DATA_CACHE_OFFSET),
            Op::LocalSet(tag),
            Op::LocalGet(narrow),
            Op::I32Const((DIRECT_MASK as i32) & DATA_LINE_MASK),
            Op::I32And,
            Op::I32Const((VALID | DIRTY) as i32),
            Op::I32Or,
            Op::LocalSet(line),
        ]);
        let miss = [
            Op::LocalGet(tag),
            Op::I32Const(DIRTY as i32),
            Op::I32Or,
            Op::LocalGet(line),
            Op::I32Ne,
        ];
        if hit_only {
            self.ops(&miss).ops(&[Op::I32Eqz, Op::If]);
        }
        if charged {
            self.ops(&[
                Op::LocalGet(BUDGET),
                Op::I32Const(WRITEBACK as i32),
                Op::I32Const(0),
                Op::LocalGet(tag),
                Op::I32Const(DIRTY as i32),
                Op::I32And,
                Op::Select,
            ]);
            if operation == CREATE_DIRTY {
                self.ops(&[Op::I32Const(0)]).ops(&miss).ops(&[Op::Select]);
            }
            self.ops(&[Op::I32Sub]);
            self.affordable(bail);
        }
        self.ops(&[Op::LocalGet(slot)]);
        match operation {
            CREATE_DIRTY => self.ops(&[Op::LocalGet(line)]),
            HIT_WRITEBACK => {
                self.ops(&[Op::LocalGet(tag), Op::I32Const(!(DIRTY as i32)), Op::I32And])
            }
            _ => self.ops(&[Op::I32Const(0)]),
        };
        self.ops(&[Op::I32Store(DATA_CACHE_OFFSET)]);
        if hit_only {
            self.ops(&[Op::End]);
        }
        self.merged = None;
        self.ops(&[Op::Br(1), Op::End]);
        self.exit(bail);
        self.ops(&[Op::End]);
        Some(())
    }

    fn cop1(&mut self, i: Instruction, bail: Exit) -> Option<()> {
        let full = self.float?;
        let (rt, fs) = (i.rt(), i.rd());
        let (single, double) = (single(fs, full), double(fs, full));
        match i.rs() {
            0x00 => self.set(rt, |t| {
                t.ops(&[Op::LocalGet(CPU), Op::I32Load(single), Op::I64ExtendI32S]);
            }),
            0x01 => self.set(rt, |t| {
                t.ops(&[Op::LocalGet(CPU), Op::I64Load(double)]);
            }),
            0x04 => {
                self.ops(&[Op::LocalGet(CPU)])
                    .get32(rt)
                    .ops(&[Op::I32Store(single)]);
            }
            0x05 => {
                self.ops(&[Op::LocalGet(CPU)])
                    .get(rt)
                    .ops(&[Op::I64Store(double)]);
            }
            0x02 | 0x06 | 0x10 | 0x11 | 0x14 | 0x15 => {
                let control = matches!(i.rs(), 0x02 | 0x06) && rt != 0;
                if control {
                    self.ops(&[Op::LocalGet(CPU)])
                        .get(rt)
                        .ops(&[Op::I64Store(gpr(rt))]);
                }
                self.ops(&[Op::LocalGet(CPU), Op::I32Const(i.0 as i32), Op::CallHelper]);
                self.bail_if(bail);
                if control {
                    self.set(rt, |t| {
                        t.ops(&[Op::LocalGet(CPU), Op::I64Load(gpr(rt))]);
                    });
                }
            }
            _ => return None,
        }
        Some(())
    }

    fn load_float(&mut self, i: Instruction, wide: bool, bail: Exit) -> Option<()> {
        let full = self.float?;
        self.address(i, if wide { 8 } else { 4 }, false, bail);
        self.ops(&[Op::LocalGet(CPU), Op::LocalGet(self.left32)]);
        if wide {
            self.ops(&[Op::I64Load(0)]).swap64();
            self.ops(&[Op::I64Store(double(i.rt(), full))]);
        } else {
            self.ops(&[Op::I32Load(0)]).swap32();
            self.ops(&[Op::I32Store(single(i.rt(), full))]);
        }
        Some(())
    }

    fn store_float(&mut self, i: Instruction, wide: bool, bail: Exit) -> Option<()> {
        let full = self.float?;
        self.address(i, if wide { 8 } else { 4 }, true, bail);
        self.ops(&[Op::LocalGet(self.left32), Op::LocalGet(CPU)]);
        if wide {
            self.ops(&[Op::I64Load(double(i.rt(), full))]).swap64();
            self.ops(&[Op::I64Store(0)]);
        } else {
            self.ops(&[Op::I32Load(single(i.rt(), full))]).swap32();
            self.ops(&[Op::I32Store(0)]);
        }
        Some(())
    }

    fn special(&mut self, i: Instruction, bail: Exit) -> Option<()> {
        let (rs, rt, rd, sa) = (i.rs(), i.rt(), i.rd(), i.sa());
        let shift = i32::try_from(sa).unwrap_or_default();
        match i.funct() {
            0x00 => self.shift_word(rd, rt, Op::I32Shl, shift),
            0x02 => self.shift_word(rd, rt, Op::I32ShrU, shift),
            0x03 => self.set(rd, |t| {
                t.get(rt).ops(&[
                    Op::I64Const(i64::from(sa)),
                    Op::I64ShrS,
                    Op::I32WrapI64,
                    Op::I64ExtendI32S,
                ]);
            }),
            0x04 => self.set(rd, |t| {
                t.get32(rt).get32(rs).ops(&[Op::I32Shl, Op::I64ExtendI32S]);
            }),
            0x06 => self.set(rd, |t| {
                t.get32(rt).get32(rs).ops(&[Op::I32ShrU, Op::I64ExtendI32S]);
            }),
            0x07 => self.set(rd, |t| {
                t.get(rt).get(rs).ops(&[
                    Op::I64Const(31),
                    Op::I64And,
                    Op::I64ShrS,
                    Op::I32WrapI64,
                    Op::I64ExtendI32S,
                ]);
            }),
            0x0F => {}
            0x10 => self.set(rd, |t| {
                t.get(HI);
            }),
            0x11 => self.set(HI, |t| {
                t.get(rs);
            }),
            0x12 => self.set(rd, |t| {
                t.get(LO);
            }),
            0x13 => self.set(LO, |t| {
                t.get(rs);
            }),
            0x14 => self.binary(rd, rs, rt, Op::I64Shl, true),
            0x16 => self.binary(rd, rs, rt, Op::I64ShrU, true),
            0x17 => self.binary(rd, rs, rt, Op::I64ShrS, true),
            0x18 => self.multiply(rs, rt, Op::I64ExtendI32S),
            0x19 => self.multiply(rs, rt, Op::I64ExtendI32U),
            0x1A => self.divide_word(rs, rt, true),
            0x1B => self.divide_word(rs, rt, false),
            0x1E => self.divide_double(rs, rt, true),
            0x1F => self.divide_double(rs, rt, false),
            0x20 => self.overflow_word(rd, rs, Operand::Register(rt), Op::I64Add, bail),
            0x21 => self.set(rd, |t| {
                t.get32(rs).get32(rt).ops(&[Op::I32Add, Op::I64ExtendI32S]);
            }),
            0x22 => self.overflow_word(rd, rs, Operand::Register(rt), Op::I64Sub, bail),
            0x23 => self.set(rd, |t| {
                t.get32(rs).get32(rt).ops(&[Op::I32Sub, Op::I64ExtendI32S]);
            }),
            0x24 => self.binary(rd, rs, rt, Op::I64And, false),
            0x25 => self.binary(rd, rs, rt, Op::I64Or, false),
            0x26 => self.binary(rd, rs, rt, Op::I64Xor, false),
            0x27 => self.set(rd, |t| {
                t.get(rs)
                    .get(rt)
                    .ops(&[Op::I64Or, Op::I64Const(-1), Op::I64Xor]);
            }),
            0x2A => self.set(rd, |t| {
                t.get(rs).get(rt).ops(&[Op::I64LtS, Op::I64ExtendI32U]);
            }),
            0x2B => self.set(rd, |t| {
                t.get(rs).get(rt).ops(&[Op::I64LtU, Op::I64ExtendI32U]);
            }),
            0x2C => self.overflow_double(rd, rs, Operand::Register(rt), Op::I64Add, bail),
            0x2D => self.binary(rd, rs, rt, Op::I64Add, false),
            0x2E => self.overflow_double(rd, rs, Operand::Register(rt), Op::I64Sub, bail),
            0x2F => self.binary(rd, rs, rt, Op::I64Sub, false),
            0x30 => self.trap(rs, rt, Op::I64GeS, bail),
            0x31 => self.trap(rs, rt, Op::I64GeU, bail),
            0x32 => self.trap(rs, rt, Op::I64LtS, bail),
            0x33 => self.trap(rs, rt, Op::I64LtU, bail),
            0x34 => self.trap(rs, rt, Op::I64Eq, bail),
            0x36 => self.trap(rs, rt, Op::I64Ne, bail),
            0x38 => self.shift_double(rd, rt, Op::I64Shl, sa),
            0x3A => self.shift_double(rd, rt, Op::I64ShrU, sa),
            0x3B => self.shift_double(rd, rt, Op::I64ShrS, sa),
            0x3C => self.shift_double(rd, rt, Op::I64Shl, sa + 32),
            0x3E => self.shift_double(rd, rt, Op::I64ShrU, sa + 32),
            0x3F => self.shift_double(rd, rt, Op::I64ShrS, sa + 32),
            _ => return None,
        }
        Some(())
    }

    fn regimm(&mut self, i: Instruction, bail: Exit) -> Option<()> {
        let signed = i.signed_immediate() as i64;
        let op = match i.rt() {
            0x08 => Op::I64GeS,
            0x09 => Op::I64GeU,
            0x0A => Op::I64LtS,
            0x0B => Op::I64LtU,
            0x0C => Op::I64Eq,
            0x0E => Op::I64Ne,
            _ => return None,
        };
        self.get(i.rs()).ops(&[Op::I64Const(signed), op]);
        self.bail_if(bail);
        Some(())
    }

    fn shift_word(&mut self, rd: usize, rt: usize, op: Op, shift: i32) {
        self.set(rd, |t| {
            t.get32(rt)
                .ops(&[Op::I32Const(shift), op, Op::I64ExtendI32S]);
        });
    }

    fn shift_double(&mut self, rd: usize, rt: usize, op: Op, shift: u32) {
        self.set(rd, |t| {
            t.get(rt).ops(&[Op::I64Const(i64::from(shift)), op]);
        });
    }

    fn binary(&mut self, rd: usize, rs: usize, rt: usize, op: Op, swapped: bool) {
        let (first, second) = if swapped { (rt, rs) } else { (rs, rt) };
        self.set(rd, |t| {
            t.get(first).get(second).ops(&[op]);
        });
    }

    fn logical(&mut self, rt: usize, rs: usize, op: Op, value: i64) {
        self.set(rt, |t| {
            t.get(rs).ops(&[Op::I64Const(value), op]);
        });
    }

    fn compare(&mut self, rt: usize, rs: usize, op: Op, value: i64) {
        self.set(rt, |t| {
            t.get(rs).ops(&[Op::I64Const(value), op, Op::I64ExtendI32U]);
        });
    }

    fn trap(&mut self, rs: usize, rt: usize, op: Op, bail: Exit) {
        self.get(rs).get(rt).ops(&[op]);
        self.bail_if(bail);
    }

    fn operand(&mut self, operand: Operand, word: bool) {
        match operand {
            Operand::Immediate(value) => {
                self.ops(&[Op::I64Const(value)]);
            }
            Operand::Register(register) if word => {
                self.get32(register).ops(&[Op::I64ExtendI32S]);
            }
            Operand::Register(register) => {
                self.get(register);
            }
        }
    }

    fn overflow_word(&mut self, rd: usize, rs: usize, operand: Operand, op: Op, bail: Exit) {
        let result = self.result;
        self.get32(rs).ops(&[Op::I64ExtendI32S]);
        self.operand(operand, true);
        self.ops(&[
            op,
            Op::LocalTee(result),
            Op::LocalGet(result),
            Op::I32WrapI64,
            Op::I64ExtendI32S,
            Op::I64Ne,
        ]);
        self.bail_if(bail);
        self.set(rd, |t| {
            t.ops(&[Op::LocalGet(result)]);
        });
    }

    fn overflow_double(&mut self, rd: usize, rs: usize, operand: Operand, op: Op, bail: Exit) {
        let (left, right, result) = (self.left64, self.right64, self.result);
        self.get(rs).ops(&[Op::LocalSet(left)]);
        self.operand(operand, false);
        self.ops(&[
            Op::LocalSet(right),
            Op::LocalGet(left),
            Op::LocalGet(right),
            op,
            Op::LocalSet(result),
            Op::LocalGet(left),
            Op::LocalGet(result),
            Op::I64Xor,
        ]);
        let other = if op == Op::I64Add {
            [Op::LocalGet(right), Op::LocalGet(result)]
        } else {
            [Op::LocalGet(left), Op::LocalGet(right)]
        };
        self.ops(&other)
            .ops(&[Op::I64Xor, Op::I64And, Op::I64Const(0), Op::I64LtS]);
        self.bail_if(bail);
        self.set(rd, |t| {
            t.ops(&[Op::LocalGet(result)]);
        });
    }

    fn multiply(&mut self, rs: usize, rt: usize, extend: Op) {
        let result = self.result;
        self.get32(rs)
            .ops(&[extend])
            .get32(rt)
            .ops(&[extend, Op::I64Mul, Op::LocalSet(result)]);
        self.set(LO, |t| {
            t.ops(&[Op::LocalGet(result), Op::I32WrapI64, Op::I64ExtendI32S]);
        });
        self.set(HI, |t| {
            t.ops(&[
                Op::LocalGet(result),
                Op::I64Const(32),
                Op::I64ShrU,
                Op::I32WrapI64,
                Op::I64ExtendI32S,
            ]);
        });
    }

    fn divide_word(&mut self, rs: usize, rt: usize, signed: bool) {
        let (left, right) = (self.left32, self.right32);
        self.get32(rs).ops(&[Op::LocalSet(left)]);
        self.get32(rt)
            .ops(&[Op::LocalSet(right), Op::LocalGet(right), Op::I32Eqz, Op::If]);
        self.set(LO, |t| {
            if signed {
                t.ops(&[
                    Op::I64Const(1),
                    Op::I64Const(-1),
                    Op::LocalGet(left),
                    Op::I32Const(0),
                    Op::I32LtS,
                    Op::Select,
                ]);
            } else {
                t.ops(&[Op::I64Const(-1)]);
            }
        });
        self.set(HI, |t| {
            t.ops(&[Op::LocalGet(left), Op::I64ExtendI32S]);
        });
        self.ops(&[Op::Else]);
        if signed {
            self.ops(&[Op::LocalGet(right), Op::I32Const(-1), Op::I32Eq, Op::If]);
            self.set(LO, |t| {
                t.ops(&[
                    Op::I32Const(0),
                    Op::LocalGet(left),
                    Op::I32Sub,
                    Op::I64ExtendI32S,
                ]);
            });
            self.set(HI, |t| {
                t.ops(&[Op::I64Const(0)]);
            });
            self.ops(&[Op::Else]);
        }
        let (quotient, remainder) = if signed {
            (Op::I32DivS, Op::I32RemS)
        } else {
            (Op::I32DivU, Op::I32RemU)
        };
        for (register, op) in [(LO, quotient), (HI, remainder)] {
            self.set(register, |t| {
                t.ops(&[
                    Op::LocalGet(left),
                    Op::LocalGet(right),
                    op,
                    Op::I64ExtendI32S,
                ]);
            });
        }
        if signed {
            self.ops(&[Op::End]);
        }
        self.ops(&[Op::End]);
    }

    fn divide_double(&mut self, rs: usize, rt: usize, signed: bool) {
        let (left, right) = (self.left64, self.right64);
        self.get(rs).ops(&[Op::LocalSet(left)]);
        self.get(rt)
            .ops(&[Op::LocalSet(right), Op::LocalGet(right), Op::I64Eqz, Op::If]);
        self.set(LO, |t| {
            if signed {
                t.ops(&[
                    Op::I64Const(1),
                    Op::I64Const(-1),
                    Op::LocalGet(left),
                    Op::I64Const(0),
                    Op::I64LtS,
                    Op::Select,
                ]);
            } else {
                t.ops(&[Op::I64Const(-1)]);
            }
        });
        self.set(HI, |t| {
            t.ops(&[Op::LocalGet(left)]);
        });
        self.ops(&[Op::Else]);
        if signed {
            self.ops(&[Op::LocalGet(right), Op::I64Const(-1), Op::I64Eq, Op::If]);
            self.set(LO, |t| {
                t.ops(&[Op::I64Const(0), Op::LocalGet(left), Op::I64Sub]);
            });
            self.set(HI, |t| {
                t.ops(&[Op::I64Const(0)]);
            });
            self.ops(&[Op::Else]);
        }
        let (quotient, remainder) = if signed {
            (Op::I64DivS, Op::I64RemS)
        } else {
            (Op::I64DivU, Op::I64RemU)
        };
        for (register, op) in [(LO, quotient), (HI, remainder)] {
            self.set(register, |t| {
                t.ops(&[Op::LocalGet(left), Op::LocalGet(right), op]);
            });
        }
        if signed {
            self.ops(&[Op::End]);
        }
        self.ops(&[Op::End]);
    }

    fn address(&mut self, i: Instruction, size: u32, store: bool, bail: Exit) {
        let mask = SEGMENT_MASK | (DIRECT_MASK & !self.ram_mask) | (size - 1);
        let (wide, narrow) = (self.left64, self.left32);
        self.ops(&[Op::Block, Op::Block]);
        self.merged = Some((self.function.depth(), bail));
        self.get(i.rs()).ops(&[
            Op::I64Const(i.signed_immediate() as i64),
            Op::I64Add,
            Op::LocalTee(wide),
            Op::I32WrapI64,
            Op::LocalTee(narrow),
            Op::I64ExtendI32S,
            Op::LocalGet(wide),
            Op::I64Ne,
        ]);
        self.bail_if(bail);
        self.ops(&[
            Op::LocalGet(narrow),
            Op::I32Const(mask as i32),
            Op::I32And,
            Op::I32Const(DIRECT as i32),
            Op::I32Ne,
        ]);
        if self.tlb {
            self.ops(&[
                Op::If,
                Op::LocalGet(CPU),
                Op::LocalGet(narrow),
                Op::I32Const((size - 1 + if store { STORE_MODE } else { 0 }) as i32),
                Op::CallInternal,
                Op::LocalTee(narrow),
                Op::I32Const(UNMAPPED),
                Op::I32Eq,
            ]);
            self.bail_if(bail);
            self.ops(&[Op::End]);
            self.mapped = true;
        } else {
            self.bail_if(bail);
        }
        let pages = (self.ram_mask + 1) >> PAGE_SHIFT;
        let table = FENCE_BYTES * if store { pages + 1 } else { 1 };
        self.ops(&[
            Op::LocalGet(narrow),
            Op::I32Const(self.ram_mask as i32),
            Op::I32And,
            Op::LocalSet(narrow),
            Op::LocalGet(self.settled),
            Op::LocalGet(FENCES),
            Op::LocalGet(narrow),
            Op::I32Const(PAGE_SHIFT as i32),
            Op::I32ShrU,
            Op::I32Const(3),
            Op::I32Shl,
            Op::I32Add,
            Op::I64Load(table),
            Op::I64LtU,
        ]);
        self.bail_if(bail);
        if store {
            self.ops(&[
                Op::LocalGet(CODE),
                Op::LocalGet(narrow),
                Op::I32Const(CODE_PAGE_SHIFT as i32),
                Op::I32ShrU,
                Op::I32Add,
                Op::I32Load8U(0),
            ]);
            self.bail_if(bail);
        }
        self.access(size, store, bail);
        self.merged = None;
        self.ops(&[Op::Br(1), Op::End]);
        self.exit(bail);
        self.ops(&[Op::End]);
        self.ops(&[
            Op::LocalGet(RDRAM),
            Op::LocalGet(narrow),
            Op::I32Add,
            Op::LocalSet(narrow),
        ]);
    }

    fn access(&mut self, size: u32, store: bool, bail: Exit) {
        let (wide, narrow) = (self.left64, self.left32);
        let (slot, tag, line) = (self.slot, self.tag, self.line);
        let uncached = match (store, size) {
            (true, _) => UNCACHED_WRITE,
            (false, 8) => UNCACHED_DOUBLEWORD,
            (false, _) => UNCACHED_WORD,
        };
        let dirty = if store { DIRTY as i32 } else { 0 };
        self.ops(&[
            Op::LocalGet(wide),
            Op::I32WrapI64,
            Op::I32Const(SEGMENT_BITS),
            Op::I32And,
            Op::I32Const(UNCACHED_SEGMENT as i32),
            Op::I32Eq,
            Op::If,
            Op::LocalGet(BUDGET),
            Op::I32Const(uncached as i32),
            Op::I32Sub,
        ]);
        self.affordable(bail);
        self.ops(&[
            Op::Else,
            Op::LocalGet(CPU),
            Op::LocalGet(wide),
            Op::I32WrapI64,
            Op::I32Const(2),
            Op::I32ShrU,
            Op::I32Const(DATA_SLOT_MASK),
            Op::I32And,
            Op::I32Add,
            Op::LocalTee(slot),
            Op::I32Load(DATA_CACHE_OFFSET),
            Op::LocalTee(tag),
            Op::I32Const(DIRTY as i32),
            Op::I32Or,
            Op::LocalGet(narrow),
            Op::I32Const(DATA_LINE_MASK),
            Op::I32And,
            Op::I32Const((VALID | DIRTY) as i32),
            Op::I32Or,
            Op::LocalTee(line),
            Op::I32Ne,
            Op::If,
            Op::LocalGet(BUDGET),
            Op::I32Const((DATA_MISS + WRITEBACK) as i32),
            Op::I32Const(DATA_MISS as i32),
            Op::LocalGet(tag),
            Op::I32Const(DIRTY as i32),
            Op::I32And,
            Op::Select,
            Op::I32Sub,
        ]);
        self.affordable(bail);
        self.ops(&[
            Op::LocalGet(slot),
            Op::LocalGet(line),
            Op::I32Const(!(DIRTY as i32) | dirty),
            Op::I32And,
            Op::I32Store(DATA_CACHE_OFFSET),
            Op::End,
        ]);
        if store {
            self.ops(&[
                Op::LocalGet(slot),
                Op::LocalGet(line),
                Op::I32Store(DATA_CACHE_OFFSET),
            ]);
        }
        self.ops(&[Op::End]);
    }

    fn load(&mut self, i: Instruction, size: u32, bail: Exit, read: &[Op]) {
        self.address(i, size, false, bail);
        let narrow = self.left32;
        let signed = matches!(i.opcode(), 0x21 | 0x23);
        self.set(i.rt(), |t| {
            t.ops(&[Op::LocalGet(narrow)]).ops(read);
            match size {
                2 => {
                    t.swap16();
                    if signed {
                        t.ops(&[Op::I32Extend16S, Op::I64ExtendI32S]);
                    } else {
                        t.ops(&[Op::I64ExtendI32U]);
                    }
                }
                4 => {
                    t.swap32();
                    t.ops(&[if signed {
                        Op::I64ExtendI32S
                    } else {
                        Op::I64ExtendI32U
                    }]);
                }
                8 => t.swap64(),
                _ => {}
            }
        });
    }

    fn store_memory(&mut self, i: Instruction, size: u32, bail: Exit) {
        self.address(i, size, true, bail);
        self.ops(&[Op::LocalGet(self.left32)]);
        match size {
            1 => {
                self.get32(i.rt()).ops(&[Op::I32Store8(0)]);
            }
            2 => {
                self.get32(i.rt()).swap16();
                self.ops(&[Op::I32Store16(0)]);
            }
            4 => {
                self.get32(i.rt()).swap32();
                self.ops(&[Op::I32Store(0)]);
            }
            _ => {
                self.get(i.rt()).swap64();
                self.ops(&[Op::I64Store(0)]);
            }
        }
    }

    fn swap16(&mut self) {
        let swap = self.swap;
        self.ops(&[
            Op::I32Const(0xFFFF),
            Op::I32And,
            Op::LocalTee(swap),
            Op::I32Const(8),
            Op::I32Shl,
            Op::LocalGet(swap),
            Op::I32Const(8),
            Op::I32ShrU,
            Op::I32Or,
            Op::I32Const(0xFFFF),
            Op::I32And,
        ]);
    }

    fn swap32(&mut self) {
        let swap = self.swap;
        self.ops(&[
            Op::LocalTee(swap),
            Op::I32Const(8),
            Op::I32Rotl,
            Op::I32Const(LOW_BYTES),
            Op::I32And,
            Op::LocalGet(swap),
            Op::I32Const(8),
            Op::I32Rotr,
            Op::I32Const(HIGH_BYTES),
            Op::I32And,
            Op::I32Or,
        ]);
    }

    fn swap64(&mut self) {
        let result = self.result;
        self.ops(&[Op::LocalTee(result), Op::I32WrapI64]);
        self.swap32();
        self.ops(&[
            Op::I64ExtendI32U,
            Op::I64Const(32),
            Op::I64Shl,
            Op::LocalGet(result),
            Op::I64Const(32),
            Op::I64ShrU,
            Op::I32WrapI64,
        ]);
        self.swap32();
        self.ops(&[Op::I64ExtendI32U, Op::I64Or]);
    }
}

fn gpr(register: usize) -> u32 {
    GPR_OFFSET + 8 * register as u32
}

fn offset(register: usize) -> u32 {
    match register {
        HI => HI_OFFSET,
        LO => LO_OFFSET,
        register => gpr(register),
    }
}

fn registers(mask: u64) -> impl Iterator<Item = usize> {
    (1..REGISTERS).filter(move |register| mask & (1 << register) != 0)
}

fn single(register: usize, full: bool) -> u32 {
    let register = register as u32;
    if full {
        FPR_OFFSET + 8 * register
    } else {
        FPR_OFFSET + 8 * (register & !1) + 4 * (register & 1)
    }
}

fn double(register: usize, full: bool) -> u32 {
    let register = register as u32;
    FPR_OFFSET + 8 * if full { register } else { register & !1 }
}
