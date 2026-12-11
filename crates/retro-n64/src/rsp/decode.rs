use crate::Instruction;

const VECTOR_SHIFTS: [u32; 12] = [0, 1, 2, 3, 4, 4, 3, 3, 4, 4, 4, 4];

const CACHE_ENTRIES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Nop,
    Sll,
    Srl,
    Sra,
    Sllv,
    Srlv,
    Srav,
    Jr,
    Jalr,
    Break,
    Addu,
    Subu,
    And,
    Or,
    Xor,
    Nor,
    Slt,
    Sltu,
    Bltz,
    Bgez,
    Bltzal,
    Bgezal,
    J,
    Jal,
    Beq,
    Bne,
    Blez,
    Bgtz,
    Addiu,
    Slti,
    Sltiu,
    Andi,
    Ori,
    Xori,
    Lui,
    Mfc0,
    Mtc0,
    Lb,
    Lh,
    Lw,
    Lbu,
    Lhu,
    Sb,
    Sh,
    Sw,
    Mfc2,
    Cfc2,
    Mtc2,
    Ctc2,
    Lbv,
    Lsv,
    Llv,
    Ldv,
    Lqv,
    Lrv,
    Lpv,
    Luv,
    Lhv,
    Lfv,
    Ltv,
    Sbv,
    Ssv,
    Slv,
    Sdv,
    Sqv,
    Srv,
    Spv,
    Suv,
    Shv,
    Sfv,
    Swv,
    Stv,
    Vmulf,
    Vmulu,
    Vrndp,
    Vmulq,
    Vmudl,
    Vmudm,
    Vmudn,
    Vmudh,
    Vmacf,
    Vmacu,
    Vrndn,
    Vmacq,
    Vmadl,
    Vmadm,
    Vmadn,
    Vmadh,
    Vadd,
    Vsub,
    Vabs,
    Vaddc,
    Vsubc,
    Vsar,
    Vlt,
    Veq,
    Vne,
    Vge,
    Vcl,
    Vch,
    Vcr,
    Vmrg,
    Vand,
    Vnand,
    Vor,
    Vnor,
    Vxor,
    Vnxor,
    Vrcp,
    Vrcpl,
    Vrcph,
    Vmov,
    Vrsq,
    Vrsql,
    Vrsqh,
    Vnop,
    Vreserved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decoded {
    pub op: Op,
    rs: u8,
    rt: u8,
    rd: u8,
    sa: u8,
    pub element: u32,
    pub immediate: u32,
}

impl Decoded {
    pub fn rs(&self) -> usize {
        usize::from(self.rs & 31)
    }

    pub fn rt(&self) -> usize {
        usize::from(self.rt & 31)
    }

    pub fn rd(&self) -> usize {
        usize::from(self.rd & 31)
    }

    pub fn holds_the_lead(&self) -> bool {
        self.op == Op::Mfc0 && !DMA_STATE.contains(&self.immediate)
    }

    pub fn sa(&self) -> usize {
        usize::from(self.sa & 31)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeCache(Box<[(u32, Decoded); CACHE_ENTRIES]>);

impl Default for DecodeCache {
    fn default() -> Self {
        Self(Box::new([(0, decode(0)); CACHE_ENTRIES]))
    }
}

impl DecodeCache {
    pub fn get(&mut self, pc: u32, word: u32) -> Decoded {
        let entry = &mut self.0[(pc >> 2) as usize % CACHE_ENTRIES];
        if entry.0 != word {
            *entry = (word, decode(word));
        }
        entry.1
    }
}

pub fn decode(word: u32) -> Decoded {
    let i = Instruction(word);
    let signed = i.signed_immediate() as u32;
    let zero_extended = i.immediate() as u32;
    let (op, immediate) = match i.opcode() {
        0x00 => (special(i.funct()), 0),
        0x01 => {
            let op = match i.rt() & 0x11 {
                0x00 => Op::Bltz,
                0x01 => Op::Bgez,
                0x10 => Op::Bltzal,
                _ => Op::Bgezal,
            };
            (op, signed << 2)
        }
        0x02 => (Op::J, i.target() as u32),
        0x03 => (Op::Jal, i.target() as u32),
        0x04 => (Op::Beq, signed << 2),
        0x05 => (Op::Bne, signed << 2),
        0x06 => (Op::Blez, signed << 2),
        0x07 => (Op::Bgtz, signed << 2),
        0x08 | 0x09 => (Op::Addiu, signed),
        0x0A => (Op::Slti, signed),
        0x0B => (Op::Sltiu, signed),
        0x0C => (Op::Andi, zero_extended),
        0x0D => (Op::Ori, zero_extended),
        0x0E => (Op::Xori, zero_extended),
        0x0F => (Op::Lui, zero_extended << 16),
        0x10 => (cop0(i.rs()), cop0_register(i.rd() as u32)),
        0x12 => return cop2(i),
        0x20 => (Op::Lb, signed),
        0x21 => (Op::Lh, signed),
        0x23 | 0x27 => (Op::Lw, signed),
        0x24 => (Op::Lbu, signed),
        0x25 => (Op::Lhu, signed),
        0x28 => (Op::Sb, signed),
        0x29 => (Op::Sh, signed),
        0x2B => (Op::Sw, signed),
        0x32 => vector_memory(i, &LOADS),
        0x3A => vector_memory(i, &STORES),
        _ => (Op::Nop, 0),
    };
    fields(i, op, (word >> 7) & 0xF, immediate)
}

const LOADS: [Op; 12] = [
    Op::Lbv,
    Op::Lsv,
    Op::Llv,
    Op::Ldv,
    Op::Lqv,
    Op::Lrv,
    Op::Lpv,
    Op::Luv,
    Op::Lhv,
    Op::Lfv,
    Op::Nop,
    Op::Ltv,
];

const STORES: [Op; 12] = [
    Op::Sbv,
    Op::Ssv,
    Op::Slv,
    Op::Sdv,
    Op::Sqv,
    Op::Srv,
    Op::Spv,
    Op::Suv,
    Op::Shv,
    Op::Sfv,
    Op::Swv,
    Op::Stv,
];

fn fields(i: Instruction, op: Op, element: u32, immediate: u32) -> Decoded {
    Decoded {
        op,
        rs: i.rs() as u8,
        rt: i.rt() as u8,
        rd: i.rd() as u8,
        sa: i.sa() as u8,
        element,
        immediate,
    }
}

fn special(funct: u32) -> Op {
    match funct {
        0x00 => Op::Sll,
        0x02 => Op::Srl,
        0x03 => Op::Sra,
        0x04 => Op::Sllv,
        0x06 => Op::Srlv,
        0x07 => Op::Srav,
        0x08 => Op::Jr,
        0x09 => Op::Jalr,
        0x0D => Op::Break,
        0x20 | 0x21 => Op::Addu,
        0x22 | 0x23 => Op::Subu,
        0x24 => Op::And,
        0x25 => Op::Or,
        0x26 => Op::Xor,
        0x27 => Op::Nor,
        0x2A => Op::Slt,
        0x2B => Op::Sltu,
        _ => Op::Nop,
    }
}

fn cop0(rs: usize) -> Op {
    match rs {
        0x00 => Op::Mfc0,
        0x04 => Op::Mtc0,
        _ => Op::Nop,
    }
}

const DMA_STATE: [u32; 2] = [0x0404_0014, 0x0404_0018];

fn cop0_register(rd: u32) -> u32 {
    const SP_REGISTERS: u32 = 0x0404_0000;
    const DP_REGISTERS: u32 = 0x0410_0000;
    let register = rd & 0xF;
    if register < 8 {
        SP_REGISTERS + register * 4
    } else {
        DP_REGISTERS + (register - 8) * 4
    }
}

fn vector_memory(i: Instruction, ops: &[Op; 12]) -> (Op, u32) {
    let kind = i.rd();
    match VECTOR_SHIFTS.get(kind) {
        Some(shift) => {
            let offset = ((((i.0 & 0x7F) << 25) as i32) >> 25) as u32;
            (ops[kind], offset << shift)
        }
        None => (Op::Nop, 0),
    }
}

fn cop2(i: Instruction) -> Decoded {
    let op = match i.rs() {
        0x00 => Op::Mfc2,
        0x02 => Op::Cfc2,
        0x04 => Op::Mtc2,
        0x06 => Op::Ctc2,
        rs if rs & 0x10 != 0 => {
            return fields(i, compute(i.funct()), i.rs() as u32 & 0xF, 0);
        }
        _ => Op::Nop,
    };
    fields(i, op, (i.0 >> 7) & 0xF, 0)
}

fn compute(funct: u32) -> Op {
    match funct {
        0x00 => Op::Vmulf,
        0x01 => Op::Vmulu,
        0x02 => Op::Vrndp,
        0x03 => Op::Vmulq,
        0x04 => Op::Vmudl,
        0x05 => Op::Vmudm,
        0x06 => Op::Vmudn,
        0x07 => Op::Vmudh,
        0x08 => Op::Vmacf,
        0x09 => Op::Vmacu,
        0x0A => Op::Vrndn,
        0x0B => Op::Vmacq,
        0x0C => Op::Vmadl,
        0x0D => Op::Vmadm,
        0x0E => Op::Vmadn,
        0x0F => Op::Vmadh,
        0x10 => Op::Vadd,
        0x11 => Op::Vsub,
        0x13 => Op::Vabs,
        0x14 => Op::Vaddc,
        0x15 => Op::Vsubc,
        0x1D => Op::Vsar,
        0x20 => Op::Vlt,
        0x21 => Op::Veq,
        0x22 => Op::Vne,
        0x23 => Op::Vge,
        0x24 => Op::Vcl,
        0x25 => Op::Vch,
        0x26 => Op::Vcr,
        0x27 => Op::Vmrg,
        0x28 => Op::Vand,
        0x29 => Op::Vnand,
        0x2A => Op::Vor,
        0x2B => Op::Vnor,
        0x2C => Op::Vxor,
        0x2D => Op::Vnxor,
        0x30 => Op::Vrcp,
        0x31 => Op::Vrcpl,
        0x32 => Op::Vrcph,
        0x33 => Op::Vmov,
        0x34 => Op::Vrsq,
        0x35 => Op::Vrsql,
        0x36 => Op::Vrsqh,
        0x37 | 0x3F => Op::Vnop,
        _ => Op::Vreserved,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lets_the_lead_run_through_reads_of_the_dma_state() {
        let mfc0 = |rd: u32| decode(0x4000_0000 | (8 << 16) | (rd << 11));

        assert_eq!(
            [4, 5, 6, 11].map(|rd| mfc0(rd).holds_the_lead()),
            [true, false, false, true]
        );
        assert!(!decode(0x2402_FFFC).holds_the_lead());
    }

    #[test]
    fn decodes_the_fields_each_operation_needs() {
        let addiu = decode(0x2402_FFFC);
        let lqv = decode(0xC823_2081);
        let vmulf = decode(0x4B02_08C0);
        let mtc0 = decode(0x4084_4800);

        assert_eq!(
            (addiu.op, addiu.rt(), addiu.immediate),
            (Op::Addiu, 2, 0xFFFF_FFFC)
        );
        assert_eq!(
            (lqv.op, lqv.rs(), lqv.rt(), lqv.element, lqv.immediate),
            (Op::Lqv, 1, 3, 1, 16)
        );
        assert_eq!(
            (vmulf.op, vmulf.rd(), vmulf.rt(), vmulf.sa(), vmulf.element),
            (Op::Vmulf, 1, 2, 3, 8)
        );
        assert_eq!((mtc0.op, mtc0.immediate), (Op::Mtc0, 0x0410_0004));
        assert_eq!(decode(0xC803_6000).op, Op::Nop);
        assert_eq!(decode(0x4900_0000).op, Op::Nop);
        assert_eq!(decode(0xFC00_0000).op, Op::Nop);
    }

    #[test]
    fn refreshes_an_entry_when_imem_changes() {
        let mut cache = DecodeCache::default();

        assert_eq!(cache.get(8, 0).op, Op::Sll);
        assert_eq!(cache.get(8, 0x2402_0001).op, Op::Addiu);
        assert_eq!(cache.get(0x1008, 0x2402_0001).immediate, 1);
        assert_eq!(cache.get(8, 0x0000_000D).op, Op::Break);
    }
}
