mod compute;
mod decode;
mod vector;

pub use vector::Vector;

use compute::{
    Comparison, clamp_low, clamp_signed, clamp_unsigned, doubled, high, low, low_product, middle,
    mixed, mixed_swapped, rounded,
};
use decode::{DecodeCache, Decoded, Op};

use crate::Bus;

const LINK: usize = 31;
const PC_MASK: u32 = 0xFFC;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rsp {
    gpr: [u32; 32],
    vpr: [Vector; 32],
    vco: u16,
    vcc: u16,
    vce: u8,
    accumulator: [i64; 8],
    div_in: Option<u16>,
    div_out: u16,
    cache: DecodeCache,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Snapshot {
    gpr: [u32; 32],
    vpr: [Vector; 32],
    vco: u16,
    vcc: u16,
    vce: u8,
    accumulator: [i64; 8],
    div_in: Option<u16>,
    div_out: u16,
    pcs: (u32, u32),
}

impl Rsp {
    pub fn gpr(&self, index: usize) -> u32 {
        self.gpr[index]
    }

    pub fn vpr(&self, index: usize) -> Vector {
        self.vpr[index]
    }

    #[inline]
    pub fn step(&mut self, bus: &mut Bus) {
        if !bus.rsp_halted() {
            self.run(bus, 1);
        }
    }

    pub fn run(&mut self, bus: &mut Bus, steps: u64) -> u64 {
        self.execute_steps(bus, steps, false)
    }

    pub(crate) fn lead(&mut self, bus: &mut Bus, steps: u64) -> u64 {
        self.execute_steps(bus, steps, true)
    }

    pub(crate) fn snapshot(&self, bus: &Bus) -> Snapshot {
        Snapshot {
            gpr: self.gpr,
            vpr: self.vpr,
            vco: self.vco,
            vcc: self.vcc,
            vce: self.vce,
            accumulator: self.accumulator,
            div_in: self.div_in,
            div_out: self.div_out,
            pcs: bus.rsp_pc(),
        }
    }

    pub(crate) fn restore(&mut self, snapshot: &Snapshot, bus: &mut Bus) {
        self.gpr = snapshot.gpr;
        self.vpr = snapshot.vpr;
        self.vco = snapshot.vco;
        self.vcc = snapshot.vcc;
        self.vce = snapshot.vce;
        self.accumulator = snapshot.accumulator;
        self.div_in = snapshot.div_in;
        self.div_out = snapshot.div_out;
        bus.set_rsp_pcs(snapshot.pcs.0, snapshot.pcs.1);
    }

    fn execute_steps(&mut self, bus: &mut Bus, steps: u64, lead: bool) -> u64 {
        let (mut pc, mut next) = bus.rsp_pc();
        let mut executed = 0;
        while executed < steps {
            let decoded = self.cache.get(pc, bus.imem_word(pc));
            let sync = matches!(decoded.op, Op::Break | Op::Mtc0);
            if lead && (sync || decoded.op == Op::Mfc0) {
                break;
            }
            let branch = self.execute(bus, &decoded, pc, next);
            self.gpr[0] = 0;
            (pc, next) = (next, branch.unwrap_or(next + 4) & PC_MASK);
            executed += 1;
            if sync {
                break;
            }
        }
        bus.set_rsp_pcs(pc, next);
        executed
    }

    fn execute(&mut self, bus: &mut Bus, d: &Decoded, pc: u32, delay_slot: u32) -> Option<u32> {
        let rs = self.gpr[d.rs()];
        let rt = self.gpr[d.rt()];
        let immediate = d.immediate;
        let branch = |taken: bool| taken.then(|| delay_slot.wrapping_add(immediate));
        let address = rs.wrapping_add(immediate);
        match d.op {
            Op::Nop | Op::Vnop => {}
            Op::Sll => self.gpr[d.rd()] = rt << d.sa(),
            Op::Srl => self.gpr[d.rd()] = rt >> d.sa(),
            Op::Sra => self.gpr[d.rd()] = ((rt as i32) >> d.sa()) as u32,
            Op::Sllv => self.gpr[d.rd()] = rt << (rs & 31),
            Op::Srlv => self.gpr[d.rd()] = rt >> (rs & 31),
            Op::Srav => self.gpr[d.rd()] = ((rt as i32) >> (rs & 31)) as u32,
            Op::Jr => return Some(rs),
            Op::Jalr => {
                self.gpr[d.rd()] = link(pc);
                return Some(rs);
            }
            Op::Break => bus.rsp_break(),
            Op::Addu => self.gpr[d.rd()] = rs.wrapping_add(rt),
            Op::Subu => self.gpr[d.rd()] = rs.wrapping_sub(rt),
            Op::And => self.gpr[d.rd()] = rs & rt,
            Op::Or => self.gpr[d.rd()] = rs | rt,
            Op::Xor => self.gpr[d.rd()] = rs ^ rt,
            Op::Nor => self.gpr[d.rd()] = !(rs | rt),
            Op::Slt => self.gpr[d.rd()] = u32::from((rs as i32) < (rt as i32)),
            Op::Sltu => self.gpr[d.rd()] = u32::from(rs < rt),
            Op::Bltz => return branch((rs as i32) < 0),
            Op::Bgez => return branch((rs as i32) >= 0),
            Op::Bltzal => {
                self.gpr[LINK] = link(pc);
                return branch((rs as i32) < 0);
            }
            Op::Bgezal => {
                self.gpr[LINK] = link(pc);
                return branch((rs as i32) >= 0);
            }
            Op::J => return Some(immediate),
            Op::Jal => {
                self.gpr[LINK] = link(pc);
                return Some(immediate);
            }
            Op::Beq => return branch(rs == rt),
            Op::Bne => return branch(rs != rt),
            Op::Blez => return branch(rs as i32 <= 0),
            Op::Bgtz => return branch(rs as i32 > 0),
            Op::Addiu => self.gpr[d.rt()] = address,
            Op::Slti => self.gpr[d.rt()] = u32::from((rs as i32) < (immediate as i32)),
            Op::Sltiu => self.gpr[d.rt()] = u32::from(rs < immediate),
            Op::Andi => self.gpr[d.rt()] = rs & immediate,
            Op::Ori => self.gpr[d.rt()] = rs | immediate,
            Op::Xori => self.gpr[d.rt()] = rs ^ immediate,
            Op::Lui => self.gpr[d.rt()] = immediate,
            Op::Mfc0 => self.gpr[d.rt()] = bus.read_u32(immediate),
            Op::Mtc0 => bus.write_u32(immediate, rt),
            Op::Lb => self.gpr[d.rt()] = load(bus, address, 1) as i8 as u32,
            Op::Lh => self.gpr[d.rt()] = load(bus, address, 2) as i16 as u32,
            Op::Lw => self.gpr[d.rt()] = load(bus, address, 4),
            Op::Lbu => self.gpr[d.rt()] = load(bus, address, 1),
            Op::Lhu => self.gpr[d.rt()] = load(bus, address, 2),
            Op::Sb => store(bus, address, rt, 1),
            Op::Sh => store(bus, address, rt, 2),
            Op::Sw => store(bus, address, rt, 4),
            Op::Mfc2 => self.move_from_vector(d),
            Op::Cfc2 => self.move_from_control(d),
            Op::Mtc2 => self.move_to_vector(d),
            Op::Ctc2 => self.move_to_control(d),
            Op::Lbv => self.load_bytes(bus, d, address, 1),
            Op::Lsv => self.load_bytes(bus, d, address, 2),
            Op::Llv => self.load_bytes(bus, d, address, 4),
            Op::Ldv => self.load_bytes(bus, d, address, 8),
            Op::Lqv => self.load_quad(bus, d, address),
            Op::Lrv => self.load_rest(bus, d, address),
            Op::Lpv => self.load_packed(bus, d, address, 1, 8),
            Op::Luv => self.load_packed(bus, d, address, 1, 7),
            Op::Lhv => self.load_packed(bus, d, address, 2, 7),
            Op::Lfv => self.load_fourth(bus, d, address),
            Op::Ltv => self.load_transposed(bus, d, address),
            Op::Sbv => self.store_bytes(bus, d, address, 1),
            Op::Ssv => self.store_bytes(bus, d, address, 2),
            Op::Slv => self.store_bytes(bus, d, address, 4),
            Op::Sdv => self.store_bytes(bus, d, address, 8),
            Op::Sqv => self.store_quad(bus, d, address),
            Op::Srv => self.store_rest(bus, d, address),
            Op::Spv => self.store_packed(bus, d, address, true),
            Op::Suv => self.store_packed(bus, d, address, false),
            Op::Shv => self.store_half(bus, d, address),
            Op::Sfv => self.store_fourth(bus, d, address),
            Op::Swv => self.store_wrapped(bus, d, address),
            Op::Stv => self.store_transposed(bus, d, address),
            Op::Vmulf => self.vector(d, |r, s, t| r.multiply(s, t, false, rounded, clamp_signed)),
            Op::Vmulu => self.vector(d, |r, s, t| {
                r.multiply(s, t, false, rounded, clamp_unsigned)
            }),
            Op::Vrndp => self.vector(d, |r, _, t| r.round(t, d.rd(), |a| a >= 0)),
            Op::Vmulq => self.vector(d, |r, s, t| r.multiply_quantized(s, t)),
            Op::Vmudl => self.vector(d, |r, s, t| r.multiply(s, t, false, low_product, low)),
            Op::Vmudm => self.vector(d, |r, s, t| r.multiply(s, t, false, mixed, middle)),
            Op::Vmudn => self.vector(d, |r, s, t| r.multiply(s, t, false, mixed_swapped, low)),
            Op::Vmudh => self.vector(d, |r, s, t| r.multiply(s, t, false, high, clamp_signed)),
            Op::Vmacf => self.vector(d, |r, s, t| r.multiply(s, t, true, doubled, clamp_signed)),
            Op::Vmacu => self.vector(d, |r, s, t| r.multiply(s, t, true, doubled, clamp_unsigned)),
            Op::Vrndn => self.vector(d, |r, _, t| r.round(t, d.rd(), |a| a < 0)),
            Op::Vmacq => self.vector(d, |r, _, _| r.accumulate_quantized()),
            Op::Vmadl => self.vector(d, |r, s, t| r.multiply(s, t, true, low_product, clamp_low)),
            Op::Vmadm => self.vector(d, |r, s, t| r.multiply(s, t, true, mixed, clamp_signed)),
            Op::Vmadn => self.vector(d, |r, s, t| {
                r.multiply(s, t, true, mixed_swapped, clamp_low)
            }),
            Op::Vmadh => self.vector(d, |r, s, t| r.multiply(s, t, true, high, clamp_signed)),
            Op::Vadd => self.vector(d, |r, s, t| r.add(s, t, |s, t, carry| s + t + carry)),
            Op::Vsub => self.vector(d, |r, s, t| r.add(s, t, |s, t, carry| s - t - carry)),
            Op::Vabs => self.vector(d, |r, s, t| r.absolute(s, t)),
            Op::Vaddc => self.vector(d, |r, s, t| r.add_carry(s, t)),
            Op::Vsubc => self.vector(d, |r, s, t| r.subtract_carry(s, t)),
            Op::Vsar => self.vector(d, |r, _, _| r.read_accumulator(d.element)),
            Op::Vlt => self.vector(d, |r, s, t| r.compare(s, t, Comparison::Less)),
            Op::Veq => self.vector(d, |r, s, t| r.compare(s, t, Comparison::Equal)),
            Op::Vne => self.vector(d, |r, s, t| r.compare(s, t, Comparison::NotEqual)),
            Op::Vge => self.vector(d, |r, s, t| r.compare(s, t, Comparison::GreaterOrEqual)),
            Op::Vcl => self.vector(d, |r, s, t| r.clip_low(s, t)),
            Op::Vch => self.vector(d, |r, s, t| r.clip_high(s, t)),
            Op::Vcr => self.vector(d, |r, s, t| r.clip_ones(s, t)),
            Op::Vmrg => self.vector(d, |r, s, t| r.merge(s, t)),
            Op::Vand => self.vector(d, |r, s, t| r.bitwise(s, t, |s, t| s & t)),
            Op::Vnand => self.vector(d, |r, s, t| r.bitwise(s, t, |s, t| !(s & t))),
            Op::Vor => self.vector(d, |r, s, t| r.bitwise(s, t, |s, t| s | t)),
            Op::Vnor => self.vector(d, |r, s, t| r.bitwise(s, t, |s, t| !(s | t))),
            Op::Vxor => self.vector(d, |r, s, t| r.bitwise(s, t, |s, t| s ^ t)),
            Op::Vnxor => self.vector(d, |r, s, t| r.bitwise(s, t, |s, t| !(s ^ t))),
            Op::Vrcp => self.vector(d, |r, _, t| r.divide(d, t, false, false)),
            Op::Vrcpl => self.vector(d, |r, _, t| r.divide(d, t, true, false)),
            Op::Vrcph | Op::Vrsqh => self.vector(d, |r, _, t| r.divide_high(d, t)),
            Op::Vmov => self.vector(d, |r, _, t| r.single_lane(d, t, t[d.rd() & 7])),
            Op::Vrsq => self.vector(d, |r, _, t| r.divide(d, t, false, true)),
            Op::Vrsql => self.vector(d, |r, _, t| r.divide(d, t, true, true)),
            Op::Vreserved => self.vector(d, |r, s, t| r.reserved(s, t)),
        }
        None
    }
}

fn link(pc: u32) -> u32 {
    (pc + 8) & PC_MASK
}

fn load(bus: &Bus, address: u32, size: u32) -> u32 {
    (0..size).fold(0, |value, offset| {
        (value << 8) | u32::from(bus.dmem_byte(address.wrapping_add(offset)))
    })
}

fn store(bus: &mut Bus, address: u32, value: u32, size: u32) {
    for offset in 0..size {
        let shift = 8 * (size - 1 - offset);
        bus.set_dmem_byte(address.wrapping_add(offset), (value >> shift) as u8);
    }
}

#[cfg(test)]
mod tests;
