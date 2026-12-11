mod compute;
mod decode;
mod vector;

pub use vector::Vector;

pub(crate) use compute::BROADCAST;
pub(crate) use decode::{Decoded, Op, decode};

use compute::{
    Comparison, clamp_low, clamp_signed, clamp_unsigned, doubled, high, low, low_product, middle,
    mixed, mixed_swapped, rounded,
};
use decode::DecodeCache;

use crate::{Bus, dmem::Dmem};

const LINK: usize = 31;
const PC_MASK: u32 = 0xFFC;

pub(crate) const GPR_OFFSET: u32 = std::mem::offset_of!(Rsp, gpr) as u32;
pub(crate) const VPR_OFFSET: u32 = std::mem::offset_of!(Rsp, vpr) as u32;
pub(crate) const ACCUMULATOR_OFFSET: u32 = std::mem::offset_of!(Rsp, accumulator) as u32;
pub(crate) const VCO_OFFSET: u32 = std::mem::offset_of!(Rsp, vco) as u32;
pub(crate) const VCC_OFFSET: u32 = std::mem::offset_of!(Rsp, vcc) as u32;
pub(crate) const VCE_OFFSET: u32 = std::mem::offset_of!(Rsp, vce) as u32;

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
        self.interpret(bus, steps, false).0
    }

    #[cfg(test)]
    pub(crate) fn image(&self) -> Vec<u8> {
        let mut image = vec![0; std::mem::size_of::<Self>()];
        let mut put = |offset: u32, bytes: &[u8]| {
            image[offset as usize..offset as usize + bytes.len()].copy_from_slice(bytes);
        };
        for (index, value) in self.gpr.iter().enumerate() {
            put(GPR_OFFSET + 4 * index as u32, &value.to_le_bytes());
        }
        for (index, lane) in self.vpr.iter().flat_map(|vector| vector.0).enumerate() {
            put(VPR_OFFSET + 2 * index as u32, &lane.to_le_bytes());
        }
        for (index, value) in self.accumulator.iter().enumerate() {
            put(ACCUMULATOR_OFFSET + 8 * index as u32, &value.to_le_bytes());
        }
        put(VCO_OFFSET, &self.vco.to_le_bytes());
        put(VCC_OFFSET, &self.vcc.to_le_bytes());
        put(VCE_OFFSET, &[self.vce]);
        image
    }

    #[cfg(test)]
    pub(crate) fn restore_image(&mut self, image: &[u8]) {
        let take = |offset: u32, length: usize| &image[offset as usize..offset as usize + length];
        for (index, value) in self.gpr.iter_mut().enumerate() {
            *value = u32::from_le_bytes(take(GPR_OFFSET + 4 * index as u32, 4).try_into().unwrap());
        }
        for (index, vector) in self.vpr.iter_mut().enumerate() {
            for (lane, value) in vector.0.iter_mut().enumerate() {
                let offset = VPR_OFFSET + 16 * index as u32 + 2 * lane as u32;
                *value = u16::from_le_bytes(take(offset, 2).try_into().unwrap());
            }
        }
        for (index, value) in self.accumulator.iter_mut().enumerate() {
            let offset = ACCUMULATOR_OFFSET + 8 * index as u32;
            *value = i64::from_le_bytes(take(offset, 8).try_into().unwrap());
        }
        self.vco = u16::from_le_bytes(take(VCO_OFFSET, 2).try_into().unwrap());
        self.vcc = u16::from_le_bytes(take(VCC_OFFSET, 2).try_into().unwrap());
        self.vce = take(VCE_OFFSET, 1)[0];
    }

    pub(crate) fn assist(&mut self, bus: &mut Bus, word: u32, pc: u32) {
        let decoded = self.cache.get(pc, word);
        self.execute(bus, &decoded, pc, (pc + 4) & PC_MASK);
        self.gpr[0] = 0;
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

    pub(crate) fn interpret(&mut self, bus: &mut Bus, steps: u64, lead: bool) -> (u64, bool) {
        let (mut pc, mut next) = bus.rsp_pc();
        let (mut executed, mut stopped) = (0, false);
        while executed < steps {
            let decoded = self.cache.get(pc, bus.imem_word(pc));
            let sync = matches!(decoded.op, Op::Break | Op::Mtc0);
            if lead && (sync || decoded.holds_the_lead()) {
                stopped = true;
                break;
            }
            let branch = self.execute(bus, &decoded, pc, next);
            self.gpr[0] = 0;
            (pc, next) = (next, branch.unwrap_or(next + 4) & PC_MASK);
            executed += 1;
            if sync {
                stopped = true;
                break;
            }
        }
        bus.set_rsp_pcs(pc, next);
        (executed, stopped)
    }

    fn execute(&mut self, bus: &mut Bus, d: &Decoded, pc: u32, delay_slot: u32) -> Option<u32> {
        let rs = self.gpr[d.rs()];
        let rt = self.gpr[d.rt()];
        let immediate = d.immediate;
        let branch = |taken: bool| taken.then(|| delay_slot.wrapping_add(immediate));
        match d.op {
            Op::Jr => return Some(rs),
            Op::Jalr => {
                self.gpr[d.rd()] = link(pc);
                return Some(rs);
            }
            Op::Break => bus.rsp_break(),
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
            Op::Mfc0 => self.gpr[d.rt()] = bus.read_u32(immediate),
            Op::Mtc0 => bus.write_u32(immediate, rt),
            _ => self.compute(bus.dmem_mut(), d),
        }
        None
    }

    fn compute(&mut self, dmem: &mut Dmem, d: &Decoded) {
        let rs = self.gpr[d.rs()];
        let rt = self.gpr[d.rt()];
        let immediate = d.immediate;
        let address = rs.wrapping_add(immediate);
        match d.op {
            Op::Sll => self.gpr[d.rd()] = rt << d.sa(),
            Op::Srl => self.gpr[d.rd()] = rt >> d.sa(),
            Op::Sra => self.gpr[d.rd()] = ((rt as i32) >> d.sa()) as u32,
            Op::Sllv => self.gpr[d.rd()] = rt << (rs & 31),
            Op::Srlv => self.gpr[d.rd()] = rt >> (rs & 31),
            Op::Srav => self.gpr[d.rd()] = ((rt as i32) >> (rs & 31)) as u32,
            Op::Addu => self.gpr[d.rd()] = rs.wrapping_add(rt),
            Op::Subu => self.gpr[d.rd()] = rs.wrapping_sub(rt),
            Op::And => self.gpr[d.rd()] = rs & rt,
            Op::Or => self.gpr[d.rd()] = rs | rt,
            Op::Xor => self.gpr[d.rd()] = rs ^ rt,
            Op::Nor => self.gpr[d.rd()] = !(rs | rt),
            Op::Slt => self.gpr[d.rd()] = u32::from((rs as i32) < (rt as i32)),
            Op::Sltu => self.gpr[d.rd()] = u32::from(rs < rt),
            Op::Addiu => self.gpr[d.rt()] = address,
            Op::Slti => self.gpr[d.rt()] = u32::from((rs as i32) < (immediate as i32)),
            Op::Sltiu => self.gpr[d.rt()] = u32::from(rs < immediate),
            Op::Andi => self.gpr[d.rt()] = rs & immediate,
            Op::Ori => self.gpr[d.rt()] = rs | immediate,
            Op::Xori => self.gpr[d.rt()] = rs ^ immediate,
            Op::Lui => self.gpr[d.rt()] = immediate,
            Op::Lb => self.gpr[d.rt()] = load(dmem, address, 1) as i8 as u32,
            Op::Lh => self.gpr[d.rt()] = load(dmem, address, 2) as i16 as u32,
            Op::Lw => self.gpr[d.rt()] = load(dmem, address, 4),
            Op::Lbu => self.gpr[d.rt()] = load(dmem, address, 1),
            Op::Lhu => self.gpr[d.rt()] = load(dmem, address, 2),
            Op::Sb => store(dmem, address, rt, 1),
            Op::Sh => store(dmem, address, rt, 2),
            Op::Sw => store(dmem, address, rt, 4),
            Op::Mfc2 => self.move_from_vector(d),
            Op::Cfc2 => self.move_from_control(d),
            Op::Mtc2 => self.move_to_vector(d),
            Op::Ctc2 => self.move_to_control(d),
            Op::Lbv => self.load_bytes(dmem, d, address, 1),
            Op::Lsv => self.load_bytes(dmem, d, address, 2),
            Op::Llv => self.load_bytes(dmem, d, address, 4),
            Op::Ldv => self.load_bytes(dmem, d, address, 8),
            Op::Lqv => self.load_quad(dmem, d, address),
            Op::Lrv => self.load_rest(dmem, d, address),
            Op::Lpv => self.load_packed(dmem, d, address, 1, 8),
            Op::Luv => self.load_packed(dmem, d, address, 1, 7),
            Op::Lhv => self.load_packed(dmem, d, address, 2, 7),
            Op::Lfv => self.load_fourth(dmem, d, address),
            Op::Ltv => self.load_transposed(dmem, d, address),
            Op::Sbv => self.store_bytes(dmem, d, address, 1),
            Op::Ssv => self.store_bytes(dmem, d, address, 2),
            Op::Slv => self.store_bytes(dmem, d, address, 4),
            Op::Sdv => self.store_bytes(dmem, d, address, 8),
            Op::Sqv => self.store_quad(dmem, d, address),
            Op::Srv => self.store_rest(dmem, d, address),
            Op::Spv => self.store_packed(dmem, d, address, true),
            Op::Suv => self.store_packed(dmem, d, address, false),
            Op::Shv => self.store_half(dmem, d, address),
            Op::Sfv => self.store_fourth(dmem, d, address),
            Op::Swv => self.store_wrapped(dmem, d, address),
            Op::Stv => self.store_transposed(dmem, d, address),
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
            _ => {}
        }
    }
}

fn link(pc: u32) -> u32 {
    (pc + 8) & PC_MASK
}

fn load(dmem: &Dmem, address: u32, size: u32) -> u32 {
    (0..size).fold(0, |value, offset| {
        (value << 8) | u32::from(dmem.byte(address.wrapping_add(offset)))
    })
}

fn store(dmem: &mut Dmem, address: u32, value: u32, size: u32) {
    for offset in 0..size {
        let shift = 8 * (size - 1 - offset);
        dmem.set_byte(address.wrapping_add(offset), (value >> shift) as u8);
    }
}

#[cfg(test)]
mod tests;
