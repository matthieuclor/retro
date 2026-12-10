use super::{Rsp, decode::Decoded};
use crate::Bus;

const LANES: u32 = 8;
const BYTES: u32 = 16;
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

impl Rsp {
    pub(super) fn move_from_vector(&mut self, d: &Decoded) {
        let vector = self.vpr[d.rd()];
        let value = u16::from_be_bytes([vector.byte(d.element), vector.byte(d.element + 1)]);
        self.gpr[d.rt()] = value as i16 as u32;
    }

    pub(super) fn move_from_control(&mut self, d: &Decoded) {
        self.gpr[d.rt()] = match d.rd() & 3 {
            0 => self.vco as i16 as u32,
            1 => self.vcc as i16 as u32,
            _ => u32::from(self.vce),
        }
    }

    pub(super) fn move_to_vector(&mut self, d: &Decoded) {
        let value = self.gpr[d.rt()];
        let vector = &mut self.vpr[d.rd()];
        vector.set_byte(d.element, (value >> 8) as u8);
        if d.element != BYTES - 1 {
            vector.set_byte(d.element + 1, value as u8);
        }
    }

    pub(super) fn move_to_control(&mut self, d: &Decoded) {
        let value = self.gpr[d.rt()];
        match d.rd() & 3 {
            0 => self.vco = value as u16,
            1 => self.vcc = value as u16,
            _ => self.vce = value as u8,
        }
    }

    pub(super) fn load_bytes(&mut self, bus: &Bus, d: &Decoded, address: u32, count: u32) {
        let e = d.element;
        let register = &mut self.vpr[d.rt()];
        for offset in 0..count.min(BYTES - e) {
            register.set_byte(e + offset, bus.dmem_byte(address.wrapping_add(offset)));
        }
    }

    pub(super) fn load_quad(&mut self, bus: &Bus, d: &Decoded, address: u32) {
        self.load_bytes(bus, d, address, BYTES - (address & 15));
    }

    pub(super) fn load_rest(&mut self, bus: &Bus, d: &Decoded, address: u32) {
        let start = BYTES - (address & 15) + d.element;
        let aligned = address & !15;
        let register = &mut self.vpr[d.rt()];
        for index in start..BYTES {
            register.set_byte(index, bus.dmem_byte(aligned + index - start));
        }
    }

    pub(super) fn load_packed(
        &mut self,
        bus: &Bus,
        d: &Decoded,
        address: u32,
        step: u32,
        shift: u32,
    ) {
        let index = (address & 7).wrapping_sub(d.element);
        let aligned = address & !7;
        let register = &mut self.vpr[d.rt()];
        for lane in 0..LANES {
            let byte = bus.dmem_byte(aligned + (index.wrapping_add(lane * step) & 15));
            register.0[lane as usize] = u16::from(byte) << shift;
        }
    }

    pub(super) fn load_fourth(&mut self, bus: &Bus, d: &Decoded, address: u32) {
        let e = d.element;
        let index = (address & 7).wrapping_sub(e);
        let aligned = address & !7;
        let mut packed = Vector::default();
        for lane in 0..4 {
            let first = index.wrapping_add(lane * 4);
            packed.0[lane as usize] = u16::from(bus.dmem_byte(aligned + (first & 15))) << 7;
            packed.0[lane as usize + 4] =
                u16::from(bus.dmem_byte(aligned + (first.wrapping_add(8) & 15))) << 7;
        }
        let register = &mut self.vpr[d.rt()];
        for index in e..(e + 8).min(BYTES) {
            register.set_byte(index, packed.byte(index));
        }
    }

    pub(super) fn load_transposed(&mut self, bus: &Bus, d: &Decoded, address: u32) {
        let e = d.element;
        let begin = address & !7;
        let mut current = begin + ((e + (address & 8)) & 15);
        let base = d.rt() & !7;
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

    pub(super) fn store_bytes(&self, bus: &mut Bus, d: &Decoded, address: u32, count: u32) {
        let register = self.vpr[d.rt()];
        for offset in 0..count {
            bus.set_dmem_byte(
                address.wrapping_add(offset),
                register.byte(d.element + offset),
            );
        }
    }

    pub(super) fn store_quad(&self, bus: &mut Bus, d: &Decoded, address: u32) {
        self.store_bytes(bus, d, address, BYTES - (address & 15));
    }

    pub(super) fn store_rest(&self, bus: &mut Bus, d: &Decoded, address: u32) {
        let register = self.vpr[d.rt()];
        let length = address & 15;
        let aligned = address & !15;
        for offset in 0..length {
            let byte = register.byte(d.element + offset + BYTES - length);
            bus.set_dmem_byte(aligned + offset, byte);
        }
    }

    pub(super) fn store_packed(&self, bus: &mut Bus, d: &Decoded, address: u32, signed: bool) {
        let register = self.vpr[d.rt()];
        for offset in 0..LANES {
            let index = d.element + offset;
            let byte = if (index & 15 < 8) == signed {
                register.byte((index & 7) << 1)
            } else {
                (register.lane(index) >> 7) as u8
            };
            bus.set_dmem_byte(address.wrapping_add(offset), byte);
        }
    }

    pub(super) fn store_half(&self, bus: &mut Bus, d: &Decoded, address: u32) {
        let register = self.vpr[d.rt()];
        let index = address & 7;
        let aligned = address & !7;
        for lane in 0..LANES {
            let byte = d.element + lane * 2;
            let value = (register.byte(byte) << 1) | (register.byte(byte + 1) >> 7);
            bus.set_dmem_byte(aligned + ((index + lane * 2) & 15), value);
        }
    }

    pub(super) fn store_fourth(&self, bus: &mut Bus, d: &Decoded, address: u32) {
        let register = self.vpr[d.rt()];
        let index = address & 7;
        let aligned = address & !7;
        let lanes = SFV_LANES
            .iter()
            .find(|(element, _)| *element == d.element)
            .map(|(_, lanes)| *lanes);
        for slot in 0..4 {
            let value = lanes.map_or(0, |lanes| (register.lane(lanes[slot]) >> 7) as u8);
            bus.set_dmem_byte(aligned + ((index + slot as u32 * 4) & 15), value);
        }
    }

    pub(super) fn store_wrapped(&self, bus: &mut Bus, d: &Decoded, address: u32) {
        let register = self.vpr[d.rt()];
        let index = address & 7;
        let aligned = address & !7;
        for offset in 0..BYTES {
            let byte = register.byte(d.element + offset);
            bus.set_dmem_byte(aligned + ((index + offset) & 15), byte);
        }
    }

    pub(super) fn store_transposed(&self, bus: &mut Bus, d: &Decoded, address: u32) {
        let base = d.rt() & !7;
        let mut element = BYTES - (d.element & !1);
        let mut index = (address & 7).wrapping_sub(d.element & !1);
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
