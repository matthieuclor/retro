mod vector;

pub use vector::Vector;

use crate::{Bus, Instruction, Processor, Unimplemented};

const LINK: usize = 31;
const PC_MASK: u32 = 0xFFC;
const SP_REGISTERS: u32 = 0x0404_0000;
const DP_REGISTERS: u32 = 0x0410_0000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rsp {
    gpr: [u32; 32],
    vpr: [Vector; 32],
    vco: u16,
    vcc: u16,
    vce: u8,
}

impl Rsp {
    pub fn gpr(&self, index: usize) -> u32 {
        self.gpr[index]
    }

    pub fn vpr(&self, index: usize) -> Vector {
        self.vpr[index]
    }

    pub fn step(&mut self, bus: &mut Bus) -> Result<(), Unimplemented> {
        if bus.rsp_halted() {
            return Ok(());
        }
        let (pc, delay_slot) = bus.rsp_pc();
        let instruction = Instruction(bus.imem_word(pc));
        let target = self.execute(bus, instruction, pc, delay_slot);
        self.gpr[0] = 0;
        match target {
            Ok(branch) => {
                bus.advance_rsp_pc(branch.unwrap_or(delay_slot + 4));
                Ok(())
            }
            Err(()) => Err(Unimplemented {
                processor: Processor::Rsp,
                pc: u64::from(pc),
                instruction,
            }),
        }
    }

    fn execute(
        &mut self,
        bus: &mut Bus,
        i: Instruction,
        pc: u32,
        delay_slot: u32,
    ) -> Result<Option<u32>, ()> {
        let rs = self.gpr[i.rs()];
        let rt = self.gpr[i.rt()];
        let immediate = i.signed_immediate() as u32;
        let branch = |taken: bool| taken.then(|| delay_slot.wrapping_add(immediate << 2));
        let link = (pc + 8) & PC_MASK;
        match i.opcode() {
            0x00 => return Ok(self.special(bus, i, link)),
            0x01 => {
                if i.rt() & 0x10 != 0 {
                    self.gpr[LINK] = link;
                }
                return Ok(branch(((rs as i32) < 0) != (i.rt() & 1 != 0)));
            }
            0x02 => return Ok(Some(i.target() as u32)),
            0x03 => {
                self.gpr[LINK] = link;
                return Ok(Some(i.target() as u32));
            }
            0x04 => return Ok(branch(rs == rt)),
            0x05 => return Ok(branch(rs != rt)),
            0x06 => return Ok(branch(rs as i32 <= 0)),
            0x07 => return Ok(branch(rs as i32 > 0)),
            0x08 | 0x09 => self.gpr[i.rt()] = rs.wrapping_add(immediate),
            0x0A => self.gpr[i.rt()] = u32::from((rs as i32) < (immediate as i32)),
            0x0B => self.gpr[i.rt()] = u32::from(rs < immediate),
            0x0C => self.gpr[i.rt()] = rs & i.immediate() as u32,
            0x0D => self.gpr[i.rt()] = rs | i.immediate() as u32,
            0x0E => self.gpr[i.rt()] = rs ^ i.immediate() as u32,
            0x0F => self.gpr[i.rt()] = (i.immediate() as u32) << 16,
            0x10 => self.cop0(bus, i),
            0x12 => self.cop2(i)?,
            0x32 => self.load_vector(bus, i),
            0x3A => self.store_vector(bus, i),
            0x20 => self.gpr[i.rt()] = load(bus, rs.wrapping_add(immediate), 1) as i8 as u32,
            0x21 => self.gpr[i.rt()] = load(bus, rs.wrapping_add(immediate), 2) as i16 as u32,
            0x23 | 0x27 => self.gpr[i.rt()] = load(bus, rs.wrapping_add(immediate), 4),
            0x24 => self.gpr[i.rt()] = load(bus, rs.wrapping_add(immediate), 1),
            0x25 => self.gpr[i.rt()] = load(bus, rs.wrapping_add(immediate), 2),
            0x28 => store(bus, rs.wrapping_add(immediate), rt, 1),
            0x29 => store(bus, rs.wrapping_add(immediate), rt, 2),
            0x2B => store(bus, rs.wrapping_add(immediate), rt, 4),
            _ => {}
        }
        Ok(None)
    }

    fn special(&mut self, bus: &mut Bus, i: Instruction, link: u32) -> Option<u32> {
        let rs = self.gpr[i.rs()];
        let rt = self.gpr[i.rt()];
        let sa = i.sa();
        let value = match i.funct() {
            0x00 => rt << sa,
            0x02 => rt >> sa,
            0x03 => ((rt as i32) >> sa) as u32,
            0x04 => rt << (rs & 31),
            0x06 => rt >> (rs & 31),
            0x07 => ((rt as i32) >> (rs & 31)) as u32,
            0x08 => return Some(rs),
            0x09 => {
                self.gpr[i.rd()] = link;
                return Some(rs);
            }
            0x0D => {
                bus.rsp_break();
                return None;
            }
            0x20 | 0x21 => rs.wrapping_add(rt),
            0x22 | 0x23 => rs.wrapping_sub(rt),
            0x24 => rs & rt,
            0x25 => rs | rt,
            0x26 => rs ^ rt,
            0x27 => !(rs | rt),
            0x2A => u32::from((rs as i32) < (rt as i32)),
            0x2B => u32::from(rs < rt),
            _ => return None,
        };
        self.gpr[i.rd()] = value;
        None
    }

    fn cop0(&mut self, bus: &mut Bus, i: Instruction) {
        let register = i.rd() as u32 & 0xF;
        let address = if register < 8 {
            SP_REGISTERS + register * 4
        } else {
            DP_REGISTERS + (register - 8) * 4
        };
        match i.rs() {
            0x00 => self.gpr[i.rt()] = bus.read_u32(address),
            0x04 => bus.write_u32(address, self.gpr[i.rt()]),
            _ => {}
        }
    }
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
