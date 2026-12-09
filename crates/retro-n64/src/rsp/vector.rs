use super::Rsp;
use crate::{Bus, Instruction};

const LANES: u32 = 8;
const BYTES: u32 = 16;
const SHIFTS: [u32; 12] = [0, 1, 2, 3, 4, 4, 3, 3, 4, 4, 4, 4];
const SFV_LANES: [(u32, [u32; 4]); 8] = [
    (0, [0, 1, 2, 3]),
    (15, [0, 1, 2, 3]),
    (1, [6, 7, 4, 5]),
    (4, [1, 2, 3, 0]),
    (5, [7, 4, 5, 6]),
    (8, [4, 5, 6, 7]),
    (11, [3, 0, 1, 2]),
    (12, [5, 6, 7, 4]),
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Vector(pub [u16; 8]);

impl Vector {
    pub fn byte(&self, index: u32) -> u8 {
        let index = index & (BYTES - 1);
        let lane = self.0[(index >> 1) as usize];
        if index & 1 == 0 {
            (lane >> 8) as u8
        } else {
            lane as u8
        }
    }

    pub fn set_byte(&mut self, index: u32, value: u8) {
        let index = index & (BYTES - 1);
        let lane = &mut self.0[(index >> 1) as usize];
        *lane = if index & 1 == 0 {
            (*lane & 0x00FF) | (u16::from(value) << 8)
        } else {
            (*lane & 0xFF00) | u16::from(value)
        };
    }

    fn lane(&self, index: u32) -> u16 {
        self.0[(index & (LANES - 1)) as usize]
    }
}

fn element(i: Instruction) -> u32 {
    (i.0 >> 7) & 0xF
}

impl Rsp {
    pub(super) fn cop2(&mut self, i: Instruction) -> Result<(), ()> {
        let rt = i.rt();
        let vs = i.rd();
        let e = element(i);
        match i.rs() {
            0x00 => {
                let value = u16::from_be_bytes([self.vpr[vs].byte(e), self.vpr[vs].byte(e + 1)]);
                self.gpr[rt] = value as i16 as u32;
            }
            0x02 => {
                self.gpr[rt] = match vs & 3 {
                    0 => self.vco as i16 as u32,
                    1 => self.vcc as i16 as u32,
                    _ => u32::from(self.vce),
                }
            }
            0x04 => {
                let value = self.gpr[rt];
                self.vpr[vs].set_byte(e, (value >> 8) as u8);
                if e != BYTES - 1 {
                    self.vpr[vs].set_byte(e + 1, value as u8);
                }
            }
            0x06 => {
                let value = self.gpr[rt];
                match vs & 3 {
                    0 => self.vco = value as u16,
                    1 => self.vcc = value as u16,
                    _ => self.vce = value as u8,
                }
            }
            rs if rs & 0x10 != 0 => return Err(()),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn load_vector(&mut self, bus: &Bus, i: Instruction) {
        let Some((kind, address)) = self.vector_address(i) else {
            return;
        };
        let vt = i.rt();
        let e = element(i);
        if kind == 11 {
            return self.load_transposed(bus, vt, e, address);
        }
        let dmem = |offset: u32| bus.dmem_byte(offset);
        let register = &mut self.vpr[vt];
        match kind {
            0..=3 => {
                for offset in 0..(1 << SHIFTS[kind]) {
                    if e + offset < BYTES {
                        register.set_byte(e + offset, dmem(address.wrapping_add(offset)));
                    }
                }
            }
            4 => {
                for offset in 0..BYTES - (address & 15) {
                    if e + offset < BYTES {
                        register.set_byte(e + offset, dmem(address.wrapping_add(offset)));
                    }
                }
            }
            5 => {
                let start = BYTES - (address & 15) + e;
                let aligned = address & !15;
                for index in start..BYTES {
                    register.set_byte(index, dmem(aligned + index - start));
                }
            }
            6..=8 => {
                let (step, shift) = match kind {
                    6 => (1, 8),
                    7 => (1, 7),
                    _ => (2, 7),
                };
                let index = (address & 7).wrapping_sub(e);
                let aligned = address & !7;
                for lane in 0..LANES {
                    let byte = dmem(aligned + (index.wrapping_add(lane * step) & 15));
                    register.0[lane as usize] = u16::from(byte) << shift;
                }
            }
            9 => {
                let index = (address & 7).wrapping_sub(e);
                let aligned = address & !7;
                let mut packed = Vector::default();
                for lane in 0..4 {
                    let first = index.wrapping_add(lane * 4);
                    packed.0[lane as usize] = u16::from(dmem(aligned + (first & 15))) << 7;
                    packed.0[lane as usize + 4] =
                        u16::from(dmem(aligned + (first.wrapping_add(8) & 15))) << 7;
                }
                for index in e..(e + 8).min(BYTES) {
                    register.set_byte(index, packed.byte(index));
                }
            }
            _ => {}
        }
    }

    pub(super) fn store_vector(&self, bus: &mut Bus, i: Instruction) {
        let Some((kind, address)) = self.vector_address(i) else {
            return;
        };
        let vt = i.rt();
        let e = element(i);
        let register = self.vpr[vt];
        match kind {
            0..=3 => {
                for offset in 0..(1 << SHIFTS[kind]) {
                    bus.set_dmem_byte(address.wrapping_add(offset), register.byte(e + offset));
                }
            }
            4 => {
                for offset in 0..BYTES - (address & 15) {
                    bus.set_dmem_byte(address.wrapping_add(offset), register.byte(e + offset));
                }
            }
            5 => {
                let length = address & 15;
                let aligned = address & !15;
                for offset in 0..length {
                    let byte = register.byte(e + offset + BYTES - length);
                    bus.set_dmem_byte(aligned + offset, byte);
                }
            }
            6 | 7 => {
                for offset in 0..LANES {
                    let index = e + offset;
                    let packed = (index & 15 < 8) == (kind == 6);
                    let byte = if packed {
                        register.byte((index & 7) << 1)
                    } else {
                        (register.lane(index) >> 7) as u8
                    };
                    bus.set_dmem_byte(address.wrapping_add(offset), byte);
                }
            }
            8 => {
                let index = address & 7;
                let aligned = address & !7;
                for lane in 0..LANES {
                    let byte = e + lane * 2;
                    let value = (register.byte(byte) << 1) | (register.byte(byte + 1) >> 7);
                    bus.set_dmem_byte(aligned + ((index + lane * 2) & 15), value);
                }
            }
            9 => {
                let index = address & 7;
                let aligned = address & !7;
                let lanes = SFV_LANES
                    .iter()
                    .find(|(element, _)| *element == e)
                    .map(|(_, lanes)| *lanes);
                for slot in 0..4 {
                    let value = lanes.map_or(0, |lanes| (register.lane(lanes[slot]) >> 7) as u8);
                    bus.set_dmem_byte(aligned + ((index + slot as u32 * 4) & 15), value);
                }
            }
            10 => {
                let index = address & 7;
                let aligned = address & !7;
                for offset in 0..BYTES {
                    bus.set_dmem_byte(aligned + ((index + offset) & 15), register.byte(e + offset));
                }
            }
            _ => self.store_transposed(bus, vt, e, address),
        }
    }

    fn vector_address(&self, i: Instruction) -> Option<(usize, u32)> {
        let kind = i.rd();
        let shift = *SHIFTS.get(kind)?;
        let offset = ((((i.0 & 0x7F) << 25) as i32) >> 25) as u32;
        Some((kind, self.gpr[i.rs()].wrapping_add(offset << shift)))
    }

    fn load_transposed(&mut self, bus: &Bus, vt: usize, e: u32, address: u32) {
        let begin = address & !7;
        let mut current = begin + ((e + (address & 8)) & 15);
        let base = vt & !7;
        let mut register = (e >> 1) as usize;
        for lane in 0..LANES {
            for byte in 0..2 {
                self.vpr[base + register].set_byte(lane * 2 + byte, bus.dmem_byte(current));
                current += 1;
                if current == begin + BYTES {
                    current = begin;
                }
            }
            register = (register + 1) & 7;
        }
    }

    fn store_transposed(&self, bus: &mut Bus, vt: usize, e: u32, address: u32) {
        let base = vt & !7;
        let mut element = BYTES - (e & !1);
        let mut index = (address & 7).wrapping_sub(e & !1);
        let aligned = address & !7;
        for register in &self.vpr[base..base + 8] {
            for _ in 0..2 {
                bus.set_dmem_byte(aligned + (index & 15), register.byte(element));
                index = index.wrapping_add(1);
                element += 1;
            }
        }
    }
}
