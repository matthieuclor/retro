mod vector;

use super::super::wasm::{Function, Op, RSP_SHAPE, Value};
use crate::rsp::{Decoded, GPR_OFFSET, Op as Rsp, decode};
use vector::VECTORS;

const STATE: u32 = 0;
const BUS: u32 = 1;
const BYTES: u32 = 2;
const ENTRIES: u32 = 3;
const LENGTH: u32 = 4;
const STRIDE: u32 = 5;
const BUDGET: u32 = 6;
const ENTRY: u32 = 7;
const EXIT_LEVEL: u32 = 1;
const DISPATCH_LEVEL: u32 = 2;
const MAX_BLOCKS: usize = 64;
const BLOCK_INSTRUCTIONS: usize = 64;
const LINK: usize = 31;
const ADDRESS_MASK: i32 = 0xFFF;
const ENTRY_SHIFT: i32 = 3;
const PC_SHIFT: i64 = 32;
const NEXT_SHIFT: i64 = 48;
const STOP_SHIFT: i64 = 63;

pub const PC_MASK: u32 = 0xFFC;
const EXAMINED_WORDS: usize = 16;
pub const WORDS: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Inline,
    Helper,
    Read,
    Write,
    Control,
}

fn kind(op: Rsp) -> Kind {
    match op {
        Rsp::Mfc0 => Kind::Read,
        Rsp::Break | Rsp::Mtc0 => Kind::Write,
        Rsp::Jr
        | Rsp::Jalr
        | Rsp::Bltz
        | Rsp::Bgez
        | Rsp::Bltzal
        | Rsp::Bgezal
        | Rsp::J
        | Rsp::Jal
        | Rsp::Beq
        | Rsp::Bne
        | Rsp::Blez
        | Rsp::Bgtz => Kind::Control,
        Rsp::Nop
        | Rsp::Vnop
        | Rsp::Sll
        | Rsp::Srl
        | Rsp::Sra
        | Rsp::Sllv
        | Rsp::Srlv
        | Rsp::Srav
        | Rsp::Addu
        | Rsp::Subu
        | Rsp::And
        | Rsp::Or
        | Rsp::Xor
        | Rsp::Nor
        | Rsp::Slt
        | Rsp::Sltu
        | Rsp::Addiu
        | Rsp::Slti
        | Rsp::Sltiu
        | Rsp::Andi
        | Rsp::Ori
        | Rsp::Xori
        | Rsp::Lui
        | Rsp::Lb
        | Rsp::Lh
        | Rsp::Lw
        | Rsp::Lbu
        | Rsp::Lhu
        | Rsp::Sb
        | Rsp::Sh
        | Rsp::Sw => Kind::Inline,
        _ => Kind::Helper,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Fixed(u32),
    Register(usize),
}

fn target(d: &Decoded, branch_pc: u32) -> Target {
    match d.op {
        Rsp::Jr | Rsp::Jalr => Target::Register(d.rs()),
        Rsp::J | Rsp::Jal => Target::Fixed(d.immediate & PC_MASK),
        _ => Target::Fixed(advance(branch_pc, 1).wrapping_add(d.immediate) & PC_MASK),
    }
}

fn conditional(op: Rsp) -> bool {
    !matches!(op, Rsp::Jr | Rsp::Jalr | Rsp::J | Rsp::Jal)
}

fn links(op: Rsp) -> bool {
    matches!(op, Rsp::Jalr | Rsp::Jal | Rsp::Bltzal | Rsp::Bgezal)
}

fn advance(pc: u32, count: usize) -> u32 {
    pc.wrapping_add(4 * count as u32) & PC_MASK
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    Fall,
    Jump,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Block {
    pc: u32,
    plain: usize,
    ending: Ending,
}

impl Block {
    fn length(&self) -> usize {
        self.plain
            + match self.ending {
                Ending::Fall => 0,
                Ending::Jump => 2,
                Ending::Stop => 1,
            }
    }
}

pub struct Region {
    blocks: Vec<Block>,
    words: Vec<u32>,
    examined: [u64; EXAMINED_WORDS],
}

impl Region {
    pub fn discover(start: u32, imem: &[u8]) -> Option<Self> {
        let mut region = Self {
            blocks: Vec::new(),
            words: imem
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&bytes| u32::from_be_bytes(bytes))
                .collect(),
            examined: [0; EXAMINED_WORDS],
        };
        let mut pending = vec![start];
        while let Some(pc) = pending.pop() {
            let known = region.blocks.iter().any(|block| block.pc == pc);
            if known || region.blocks.len() == MAX_BLOCKS {
                continue;
            }
            if let Some(block) = region.scan(pc) {
                pending.extend(region.successors(&block));
                region.blocks.push(block);
            }
        }
        (!region.blocks.is_empty()).then_some(region)
    }

    pub fn entries(&self) -> Vec<(u32, u8)> {
        self.blocks
            .iter()
            .map(|block| (block.pc, block.length() as u8))
            .collect()
    }

    pub fn key(&self) -> Vec<u32> {
        let mut key: Vec<u32> = self
            .examined
            .iter()
            .flat_map(|&bits| [bits as u32, (bits >> 32) as u32])
            .collect();
        key.push(self.blocks[0].pc);
        key.extend(
            (0..WORDS)
                .filter(|&index| self.examined[index / 64] & 1 << (index % 64) != 0)
                .map(|index| self.words[index]),
        );
        key
    }

    fn word(&mut self, pc: u32) -> Decoded {
        let index = (pc >> 2) as usize;
        self.examined[index / 64] |= 1 << (index % 64);
        decode(self.words[index])
    }

    fn scan(&mut self, pc: u32) -> Option<Block> {
        if kind(self.word(pc).op) == Kind::Read {
            return Some(Block {
                pc,
                plain: 1,
                ending: Ending::Fall,
            });
        }
        let mut plain = 0;
        while plain < BLOCK_INSTRUCTIONS
            && matches!(
                kind(self.word(advance(pc, plain)).op),
                Kind::Inline | Kind::Helper
            )
        {
            plain += 1;
        }
        let end = advance(pc, plain);
        let ending = if plain == BLOCK_INSTRUCTIONS {
            Ending::Fall
        } else {
            match kind(self.word(end).op) {
                Kind::Write => Ending::Stop,
                Kind::Control if kind(self.word(advance(end, 1)).op) != Kind::Control => {
                    Ending::Jump
                }
                _ => Ending::Fall,
            }
        };
        (plain > 0 || ending != Ending::Fall).then_some(Block { pc, plain, ending })
    }

    fn successors(&mut self, block: &Block) -> Vec<u32> {
        let end = advance(block.pc, block.plain);
        match block.ending {
            Ending::Fall => return vec![end],
            Ending::Stop => return vec![advance(end, 1)],
            Ending::Jump => {}
        }
        let d = self.word(end);
        let mut successors = Vec::new();
        if kind(self.word(advance(end, 1)).op) == Kind::Write {
            return successors;
        }
        if let Target::Fixed(pc) = target(&d, end) {
            successors.push(pc);
        }
        if conditional(d.op) || links(d.op) {
            successors.push(advance(end, 2));
        }
        successors
    }
}

pub fn translate(region: &Region, shared: bool) -> Vec<u8> {
    let mut translator = Translator::new(region);
    translator.emit();
    translator.function.module(shared, None)
}

struct Translator<'a> {
    region: &'a Region,
    function: Function,
    current: usize,
    cursor: u32,
    address: u32,
    offset: u32,
    value: u32,
    condition: u32,
    target: u32,
    exit_pc: u32,
    exit_next: u32,
    stopped: u32,
    stored: u32,
    vectors: [u32; VECTORS],
    wide: u32,
}

impl<'a> Translator<'a> {
    fn new(region: &'a Region) -> Self {
        let mut function = Function::new(RSP_SHAPE);
        let [
            cursor,
            address,
            offset,
            value,
            condition,
            target,
            exit_pc,
            exit_next,
            stopped,
            stored,
        ] = [0; 10].map(|_| function.local(Value::I32));
        let wide = function.local(Value::I64);
        let vectors = [0; VECTORS].map(|_| function.local(Value::V128));
        Self {
            region,
            function,
            current: 0,
            cursor,
            address,
            offset,
            value,
            condition,
            target,
            exit_pc,
            exit_next,
            stopped,
            stored,
            vectors,
            wide,
        }
    }

    fn ops(&mut self, ops: &[Op]) -> &mut Self {
        for &op in ops {
            self.function.emit(op);
        }
        self
    }

    fn emit(&mut self) {
        let count = self.region.blocks.len();
        self.reload();
        self.ops(&[Op::Block, Op::Loop]);
        for _ in 0..count {
            self.ops(&[Op::Block]);
        }
        self.ops(&[Op::LocalGet(ENTRY), Op::BrTable(count as u32)]);
        for index in 0..count {
            self.ops(&[Op::End]);
            self.current = index;
            self.block(self.region.blocks[index]);
        }
        self.ops(&[Op::End, Op::End]);
        self.save();
        self.ops(&[
            Op::LocalGet(BUDGET),
            Op::I64ExtendI32U,
            Op::LocalGet(self.exit_pc),
            Op::I64ExtendI32U,
            Op::I64Const(PC_SHIFT),
            Op::I64Shl,
            Op::I64Or,
            Op::LocalGet(self.exit_next),
            Op::I64ExtendI32U,
            Op::I64Const(NEXT_SHIFT),
            Op::I64Shl,
            Op::I64Or,
            Op::LocalGet(self.stopped),
            Op::I64ExtendI32U,
            Op::I64Const(STOP_SHIFT),
            Op::I64Shl,
            Op::I64Or,
        ]);
    }

    fn reload(&mut self) {
        self.ops(&[
            Op::LocalGet(ENTRIES),
            Op::LocalGet(LENGTH),
            Op::I32Load(0),
            Op::I32Const(ENTRY_SHIFT),
            Op::I32Shl,
            Op::I32Add,
            Op::LocalSet(self.cursor),
        ]);
    }

    fn save(&mut self) {
        self.ops(&[
            Op::LocalGet(LENGTH),
            Op::LocalGet(self.cursor),
            Op::LocalGet(ENTRIES),
            Op::I32Sub,
            Op::I32Const(ENTRY_SHIFT),
            Op::I32ShrU,
            Op::I32Store(0),
        ]);
    }

    fn block(&mut self, block: Block) {
        self.ops(&[
            Op::LocalGet(BUDGET),
            Op::I32Const(block.length() as i32),
            Op::I32LtU,
            Op::If,
        ]);
        self.exit(block.pc, 0);
        self.ops(&[Op::End]);
        for index in 0..block.plain {
            let pc = advance(block.pc, index);
            if decode(self.word(pc)).holds_the_lead() {
                self.lead_stop(pc, index as u32);
            }
            self.instruction(pc);
        }
        let end = advance(block.pc, block.plain);
        match block.ending {
            Ending::Fall => self.transition(end, block.plain as u32, true),
            Ending::Jump => self.jump(end, block.length() as u32),
            Ending::Stop => {
                self.lead_stop(end, block.plain as u32);
                self.instruction(end);
                self.ops(&[Op::I32Const(1), Op::LocalSet(self.stopped)]);
                self.exit(advance(end, 1), block.length() as u32);
            }
        }
    }

    fn lead_stop(&mut self, pc: u32, executed: u32) {
        self.ops(&[
            Op::LocalGet(STRIDE),
            Op::If,
            Op::I32Const(1),
            Op::LocalSet(self.stopped),
        ]);
        self.exit(pc, executed);
        self.ops(&[Op::End]);
    }

    fn jump(&mut self, branch: u32, executed: u32) {
        let d = decode(self.word(branch));
        let destination = target(&d, branch);
        if let Target::Register(rs) = destination {
            self.gpr(rs);
            self.ops(&[
                Op::I32Const(PC_MASK as i32),
                Op::I32And,
                Op::LocalSet(self.target),
            ]);
        }
        if conditional(d.op) {
            self.condition(&d);
        }
        if links(d.op) {
            let register = if d.op == Rsp::Jalr { d.rd() } else { LINK };
            let link = advance(branch, 2) as i32;
            self.assign(register, |t| {
                t.ops(&[Op::I32Const(link)]);
            });
        }
        let slot = advance(branch, 1);
        let synchronizes = kind(decode(self.word(slot)).op);
        if matches!(synchronizes, Kind::Read | Kind::Write) {
            self.resolve(destination, conditional(d.op), advance(branch, 2));
            self.ops(&[
                Op::LocalGet(STRIDE),
                Op::If,
                Op::I32Const(1),
                Op::LocalSet(self.stopped),
                Op::I32Const(slot as i32),
                Op::LocalSet(self.exit_pc),
                Op::LocalGet(self.target),
                Op::LocalSet(self.exit_next),
            ]);
            self.spend(executed - 1);
            self.leave();
            self.ops(&[Op::End]);
        }
        self.instruction(slot);
        if synchronizes == Kind::Write {
            self.ops(&[Op::I32Const(1), Op::LocalSet(self.stopped)]);
            self.spend(executed);
            self.leave_to_target();
            return;
        }
        match destination {
            Target::Register(_) => self.dispatch(executed),
            Target::Fixed(pc) if conditional(d.op) => {
                self.ops(&[Op::LocalGet(self.condition), Op::If]);
                self.transition(pc, executed, false);
                self.ops(&[Op::End]);
                self.transition(advance(branch, 2), executed, true);
            }
            Target::Fixed(pc) => self.transition(pc, executed, true),
        }
    }

    fn resolve(&mut self, destination: Target, conditional: bool, fallthrough: u32) {
        let Target::Fixed(pc) = destination else {
            return;
        };
        self.ops(&[Op::I32Const(pc as i32)]);
        if conditional {
            self.ops(&[
                Op::I32Const(fallthrough as i32),
                Op::LocalGet(self.condition),
                Op::Select,
            ]);
        }
        self.ops(&[Op::LocalSet(self.target)]);
    }

    fn condition(&mut self, d: &Decoded) {
        self.gpr(d.rs());
        match d.op {
            Rsp::Beq | Rsp::Bne => {
                self.gpr(d.rt());
                self.ops(&[if d.op == Rsp::Beq {
                    Op::I32Eq
                } else {
                    Op::I32Ne
                }]);
            }
            _ => {
                let comparison = match d.op {
                    Rsp::Blez => Op::I32LeS,
                    Rsp::Bgtz => Op::I32GtS,
                    Rsp::Bltz | Rsp::Bltzal => Op::I32LtS,
                    _ => Op::I32GeS,
                };
                self.ops(&[Op::I32Const(0), comparison]);
            }
        }
        self.ops(&[Op::LocalSet(self.condition)]);
    }

    fn dispatch(&mut self, executed: u32) {
        self.spend(executed);
        for index in 0..self.region.blocks.len() {
            let pc = self.region.blocks[index].pc;
            self.ops(&[
                Op::LocalGet(self.target),
                Op::I32Const(pc as i32),
                Op::I32Eq,
                Op::If,
            ]);
            self.enter(index);
            self.ops(&[Op::End]);
        }
        self.leave_to_target();
    }

    fn leave_to_target(&mut self) {
        self.ops(&[
            Op::LocalGet(self.target),
            Op::LocalSet(self.exit_pc),
            Op::LocalGet(self.target),
            Op::I32Const(4),
            Op::I32Add,
            Op::I32Const(PC_MASK as i32),
            Op::I32And,
            Op::LocalSet(self.exit_next),
        ]);
        self.leave();
    }

    fn transition(&mut self, pc: u32, executed: u32, tail: bool) {
        match self.region.blocks.iter().position(|block| block.pc == pc) {
            Some(index) => {
                self.spend(executed);
                if !tail || index != self.current + 1 {
                    self.enter(index);
                }
            }
            None => self.exit(pc, executed),
        }
    }

    fn enter(&mut self, index: usize) {
        let depth = self.function.depth() - DISPATCH_LEVEL;
        self.ops(&[
            Op::I32Const(index as i32),
            Op::LocalSet(ENTRY),
            Op::Br(depth),
        ]);
    }

    fn exit(&mut self, pc: u32, executed: u32) {
        self.ops(&[
            Op::I32Const(pc as i32),
            Op::LocalSet(self.exit_pc),
            Op::I32Const(advance(pc, 1) as i32),
            Op::LocalSet(self.exit_next),
        ]);
        self.spend(executed);
        self.leave();
    }

    fn leave(&mut self) {
        let depth = self.function.depth() - EXIT_LEVEL;
        self.ops(&[Op::Br(depth)]);
    }

    fn spend(&mut self, executed: u32) {
        if executed > 0 {
            self.ops(&[
                Op::LocalGet(BUDGET),
                Op::I32Const(executed as i32),
                Op::I32Sub,
                Op::LocalSet(BUDGET),
            ]);
        }
    }

    fn gpr(&mut self, register: usize) {
        if register == 0 {
            self.ops(&[Op::I32Const(0)]);
        } else {
            self.ops(&[
                Op::LocalGet(STATE),
                Op::I32Load(GPR_OFFSET + 4 * register as u32),
            ]);
        }
    }

    fn assign(&mut self, register: usize, value: impl FnOnce(&mut Self)) {
        if register != 0 {
            self.ops(&[Op::LocalGet(STATE)]);
            value(self);
            self.ops(&[Op::I32Store(GPR_OFFSET + 4 * register as u32)]);
        }
    }

    fn binary(&mut self, d: &Decoded, op: Op) {
        let (rs, rt) = (d.rs(), d.rt());
        self.assign(d.rd(), |t| {
            t.gpr(rs);
            t.gpr(rt);
            t.ops(&[op]);
        });
    }

    fn shift(&mut self, d: &Decoded, op: Op, variable: bool) {
        let (rs, rt, sa) = (d.rs(), d.rt(), d.sa() as i32);
        self.assign(d.rd(), |t| {
            t.gpr(rt);
            if variable {
                t.gpr(rs);
            } else {
                t.ops(&[Op::I32Const(sa)]);
            }
            t.ops(&[op]);
        });
    }

    fn immediate(&mut self, d: &Decoded, op: Op) {
        let (rs, immediate) = (d.rs(), d.immediate as i32);
        self.assign(d.rt(), |t| {
            t.gpr(rs);
            t.ops(&[Op::I32Const(immediate), op]);
        });
    }

    fn word(&self, pc: u32) -> u32 {
        self.region.words[(pc >> 2) as usize]
    }

    fn instruction(&mut self, pc: u32) {
        let word = self.word(pc);
        let d = &decode(word);
        match d.op {
            Rsp::Sll => self.shift(d, Op::I32Shl, false),
            Rsp::Srl => self.shift(d, Op::I32ShrU, false),
            Rsp::Sra => self.shift(d, Op::I32ShrS, false),
            Rsp::Sllv => self.shift(d, Op::I32Shl, true),
            Rsp::Srlv => self.shift(d, Op::I32ShrU, true),
            Rsp::Srav => self.shift(d, Op::I32ShrS, true),
            Rsp::Addu => self.binary(d, Op::I32Add),
            Rsp::Subu => self.binary(d, Op::I32Sub),
            Rsp::And => self.binary(d, Op::I32And),
            Rsp::Or => self.binary(d, Op::I32Or),
            Rsp::Xor => self.binary(d, Op::I32Xor),
            Rsp::Slt => self.binary(d, Op::I32LtS),
            Rsp::Sltu => self.binary(d, Op::I32LtU),
            Rsp::Nor => {
                let (rs, rt) = (d.rs(), d.rt());
                self.assign(d.rd(), |t| {
                    t.gpr(rs);
                    t.gpr(rt);
                    t.ops(&[Op::I32Or, Op::I32Const(-1), Op::I32Xor]);
                });
            }
            Rsp::Addiu => self.immediate(d, Op::I32Add),
            Rsp::Slti => self.immediate(d, Op::I32LtS),
            Rsp::Sltiu => self.immediate(d, Op::I32LtU),
            Rsp::Andi => self.immediate(d, Op::I32And),
            Rsp::Ori => self.immediate(d, Op::I32Or),
            Rsp::Xori => self.immediate(d, Op::I32Xor),
            Rsp::Lui => {
                let immediate = d.immediate as i32;
                self.assign(d.rt(), |t| {
                    t.ops(&[Op::I32Const(immediate)]);
                });
            }
            Rsp::Lb => self.load(d, 1, true),
            Rsp::Lh => self.load(d, 2, true),
            Rsp::Lw => self.load(d, 4, false),
            Rsp::Lbu => self.load(d, 1, false),
            Rsp::Lhu => self.load(d, 2, false),
            Rsp::Sb => self.store(d, 1),
            Rsp::Sh => self.store(d, 2),
            Rsp::Sw => self.store(d, 4),
            Rsp::Nop | Rsp::Vnop => {}
            _ => {
                if !self.vector(d) && !self.vector_memory(d, word, pc) {
                    self.helper(word, pc);
                }
            }
        }
    }

    fn address(&mut self, d: &Decoded) {
        self.gpr(d.rs());
        self.ops(&[
            Op::I32Const(d.immediate as i32),
            Op::I32Add,
            Op::LocalSet(self.address),
        ]);
    }

    fn byte_address(&mut self, offset: u32) {
        self.ops(&[
            Op::LocalGet(BYTES),
            Op::LocalGet(self.address),
            Op::I32Const(offset as i32),
            Op::I32Add,
            Op::I32Const(ADDRESS_MASK),
            Op::I32And,
            Op::I32Add,
        ]);
    }

    fn load(&mut self, d: &Decoded, size: u32, signed: bool) {
        if d.rt() == 0 {
            return;
        }
        self.address(d);
        self.assign(d.rt(), |t| {
            for offset in 0..size {
                t.byte_address(offset);
                let sign = signed && size == 1;
                t.ops(&[if sign {
                    Op::I32Load8S(0)
                } else {
                    Op::I32Load8U(0)
                }]);
                if offset > 0 {
                    t.ops(&[Op::I32Or]);
                }
                if offset + 1 < size {
                    t.ops(&[Op::I32Const(8), Op::I32Shl]);
                }
            }
            if signed && size == 2 {
                t.ops(&[Op::I32Extend16S]);
            }
        });
    }

    fn store(&mut self, d: &Decoded, size: u32) {
        self.address(d);
        self.gpr(d.rt());
        self.ops(&[Op::LocalSet(self.stored)]);
        for offset in 0..size {
            self.ops(&[
                Op::LocalGet(self.address),
                Op::I32Const(offset as i32),
                Op::I32Add,
                Op::I32Const(ADDRESS_MASK),
                Op::I32And,
                Op::LocalSet(self.offset),
            ]);
            self.journal(&[0]);
            self.ops(&[
                Op::LocalGet(BYTES),
                Op::LocalGet(self.offset),
                Op::I32Add,
                Op::LocalGet(self.stored),
                Op::I32Const(8 * (size - 1 - offset) as i32),
                Op::I32ShrU,
                Op::I32Store8(0),
            ]);
        }
    }

    fn helper(&mut self, word: u32, pc: u32) {
        self.save();
        self.ops(&[
            Op::LocalGet(STATE),
            Op::LocalGet(BUS),
            Op::I32Const(word as i32),
            Op::I32Const(pc as i32),
            Op::CallHelper,
        ]);
        self.reload();
    }
}
