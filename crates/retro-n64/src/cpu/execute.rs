use super::{
    Cpu, Exception, Fault, Instruction,
    cop0::{
        ENTRY_HI, ENTRY_LO0, ENTRY_LO1, EPC, ERROR_EPC, INDEX, INDEX_PROBE_FAILURE, LLADDR,
        PAGE_MASK, RANDOM, STATUS, STATUS_ERL, STATUS_EXL,
    },
    sign_extend_word,
    tlb::Entry,
};
use crate::{Bus, physical_address};

const LINK: usize = 31;
const WORD_MASK: u64 = 0xFFFF_FFFF;

impl Cpu {
    pub(super) fn execute(&mut self, bus: &mut Bus, i: Instruction) -> Result<(), Fault> {
        match i.opcode() {
            0x00 => self.special(i),
            0x01 => self.regimm(i),
            0x02 => {
                let target = self.jump_target(i);
                self.spinning = target == self.pc.wrapping_sub(4);
                self.jump(target);
                Ok(())
            }
            0x03 => {
                self.gpr[LINK] = self.link();
                self.jump(self.jump_target(i));
                Ok(())
            }
            0x04 => self.branch(self.gpr[i.rs()] == self.gpr[i.rt()], i),
            0x05 => self.branch(self.gpr[i.rs()] != self.gpr[i.rt()], i),
            0x06 => self.branch((self.gpr[i.rs()] as i64) <= 0, i),
            0x07 => self.branch((self.gpr[i.rs()] as i64) > 0, i),
            0x08 => {
                let sum = (self.gpr[i.rs()] as i32).checked_add(i.signed_immediate() as i32);
                self.write(i.rt(), sign_extend_word(overflow(sum)? as u64))
            }
            0x09 => self.write(
                i.rt(),
                sign_extend_word(self.gpr[i.rs()].wrapping_add(i.signed_immediate())),
            ),
            0x0A => self.write(
                i.rt(),
                u64::from((self.gpr[i.rs()] as i64) < (i.signed_immediate() as i64)),
            ),
            0x0B => self.write(i.rt(), u64::from(self.gpr[i.rs()] < i.signed_immediate())),
            0x0C => self.write(i.rt(), self.gpr[i.rs()] & i.immediate()),
            0x0D => self.write(i.rt(), self.gpr[i.rs()] | i.immediate()),
            0x0E => self.write(i.rt(), self.gpr[i.rs()] ^ i.immediate()),
            0x0F => self.write(i.rt(), sign_extend_word(i.immediate() << 16)),
            0x10 => self.cop0_instruction(i),
            0x14 => self.branch_likely(self.gpr[i.rs()] == self.gpr[i.rt()], i),
            0x15 => self.branch_likely(self.gpr[i.rs()] != self.gpr[i.rt()], i),
            0x16 => self.branch_likely((self.gpr[i.rs()] as i64) <= 0, i),
            0x17 => self.branch_likely((self.gpr[i.rs()] as i64) > 0, i),
            0x18 => {
                let sum = (self.gpr[i.rs()] as i64).checked_add(i.signed_immediate() as i64);
                self.write(i.rt(), overflow(sum)? as u64)
            }
            0x19 => self.write(i.rt(), self.gpr[i.rs()].wrapping_add(i.signed_immediate())),
            0x1A => self.load_left(bus, i, 8),
            0x1B => self.load_right(bus, i, 8),
            0x20 => {
                let value = bus.read_u8(self.data_address(i, 1, false)?);
                self.write(i.rt(), value as i8 as i64 as u64)
            }
            0x21 => {
                let value = bus.read_u16(self.data_address(i, 2, false)?);
                self.write(i.rt(), value as i16 as i64 as u64)
            }
            0x22 => self.load_left(bus, i, 4),
            0x23 => {
                let value = bus.read_u32(self.data_address(i, 4, false)?);
                self.write(i.rt(), sign_extend_word(u64::from(value)))
            }
            0x24 => {
                let value = bus.read_u8(self.data_address(i, 1, false)?);
                self.write(i.rt(), u64::from(value))
            }
            0x25 => {
                let value = bus.read_u16(self.data_address(i, 2, false)?);
                self.write(i.rt(), u64::from(value))
            }
            0x26 => self.load_right(bus, i, 4),
            0x27 => {
                let value = bus.read_u32(self.data_address(i, 4, false)?);
                self.write(i.rt(), u64::from(value))
            }
            0x28 => {
                let address = self.data_address(i, 1, true)?;
                bus.write_u8(address, self.gpr[i.rt()] as u8);
                Ok(())
            }
            0x29 => {
                let address = self.data_address(i, 2, true)?;
                bus.write_u16(address, self.gpr[i.rt()] as u16);
                Ok(())
            }
            0x2A => self.store_left(bus, i, 4),
            0x2B => {
                let address = self.data_address(i, 4, true)?;
                bus.write_u32(address, self.gpr[i.rt()] as u32);
                Ok(())
            }
            0x2C => self.store_left(bus, i, 8),
            0x2D => self.store_right(bus, i, 8),
            0x2E => self.store_right(bus, i, 4),
            0x2F => self.cache_operation(i),
            0x30 => {
                let address = self.data_address(i, 4, false)?;
                self.link_load(address);
                self.write(i.rt(), sign_extend_word(u64::from(bus.read_u32(address))))
            }
            0x34 => {
                let address = self.data_address(i, 8, false)?;
                self.link_load(address);
                self.write(i.rt(), bus.read_u64(address))
            }
            0x37 => {
                let value = bus.read_u64(self.data_address(i, 8, false)?);
                self.write(i.rt(), value)
            }
            0x38 => {
                let address = self.data_address(i, 4, true)?;
                if self.ll_bit {
                    bus.write_u32(address, self.gpr[i.rt()] as u32);
                }
                self.write(i.rt(), u64::from(self.ll_bit))
            }
            0x3C => {
                let address = self.data_address(i, 8, true)?;
                if self.ll_bit {
                    bus.write_u64(address, self.gpr[i.rt()]);
                }
                self.write(i.rt(), u64::from(self.ll_bit))
            }
            0x3F => {
                let address = self.data_address(i, 8, true)?;
                bus.write_u64(address, self.gpr[i.rt()]);
                Ok(())
            }
            0x11 => self.cop1(i),
            0x31 => self.load_float(bus, i, 4),
            0x35 => self.load_float(bus, i, 8),
            0x39 => self.store_float(bus, i, 4),
            0x3D => self.store_float(bus, i, 8),
            _ => Err(Exception::ReservedInstruction.into()),
        }
    }

    fn special(&mut self, i: Instruction) -> Result<(), Fault> {
        let rs = self.gpr[i.rs()];
        let rt = self.gpr[i.rt()];
        let sa = i.sa();
        match i.funct() {
            0x00 => self.write(i.rd(), sign_extend_word(u64::from((rt as u32) << sa))),
            0x02 => self.write(i.rd(), sign_extend_word(u64::from((rt as u32) >> sa))),
            0x03 => self.write(i.rd(), sign_extend_word(((rt as i64) >> sa) as u64)),
            0x04 => self.write(
                i.rd(),
                sign_extend_word(u64::from((rt as u32) << (rs & 31))),
            ),
            0x06 => self.write(
                i.rd(),
                sign_extend_word(u64::from((rt as u32) >> (rs & 31))),
            ),
            0x07 => self.write(i.rd(), sign_extend_word(((rt as i64) >> (rs & 31)) as u64)),
            0x08 => {
                self.jump(rs);
                Ok(())
            }
            0x09 => {
                let link = self.link();
                self.jump(rs);
                self.write(i.rd(), link)
            }
            0x0C => Err(Exception::Syscall.into()),
            0x0D => Err(Exception::Breakpoint.into()),
            0x0F => Ok(()),
            0x10 => self.write(i.rd(), self.hi),
            0x11 => {
                self.hi = rs;
                Ok(())
            }
            0x12 => self.write(i.rd(), self.lo),
            0x13 => {
                self.lo = rs;
                Ok(())
            }
            0x14 => self.write(i.rd(), rt << (rs & 63)),
            0x16 => self.write(i.rd(), rt >> (rs & 63)),
            0x17 => self.write(i.rd(), ((rt as i64) >> (rs & 63)) as u64),
            0x18 => {
                let product = i64::from(rs as i32) * i64::from(rt as i32);
                self.set_hi_lo_words(product as u64);
                Ok(())
            }
            0x19 => {
                let product = u64::from(rs as u32) * u64::from(rt as u32);
                self.set_hi_lo_words(product);
                Ok(())
            }
            0x1A => {
                self.divide_words(rs as i32, rt as i32);
                Ok(())
            }
            0x1B => {
                self.divide_unsigned_words(rs as u32, rt as u32);
                Ok(())
            }
            0x1C => {
                let product = i128::from(rs as i64) * i128::from(rt as i64);
                self.hi = (product >> 64) as u64;
                self.lo = product as u64;
                Ok(())
            }
            0x1D => {
                let product = u128::from(rs) * u128::from(rt);
                self.hi = (product >> 64) as u64;
                self.lo = product as u64;
                Ok(())
            }
            0x1E => {
                self.divide_doublewords(rs as i64, rt as i64);
                Ok(())
            }
            0x1F => {
                self.divide_unsigned_doublewords(rs, rt);
                Ok(())
            }
            0x20 => {
                let sum = (rs as i32).checked_add(rt as i32);
                self.write(i.rd(), sign_extend_word(overflow(sum)? as u64))
            }
            0x21 => self.write(i.rd(), sign_extend_word(rs.wrapping_add(rt))),
            0x22 => {
                let difference = (rs as i32).checked_sub(rt as i32);
                self.write(i.rd(), sign_extend_word(overflow(difference)? as u64))
            }
            0x23 => self.write(i.rd(), sign_extend_word(rs.wrapping_sub(rt))),
            0x24 => self.write(i.rd(), rs & rt),
            0x25 => self.write(i.rd(), rs | rt),
            0x26 => self.write(i.rd(), rs ^ rt),
            0x27 => self.write(i.rd(), !(rs | rt)),
            0x2A => self.write(i.rd(), u64::from((rs as i64) < (rt as i64))),
            0x2B => self.write(i.rd(), u64::from(rs < rt)),
            0x2C => {
                let sum = (rs as i64).checked_add(rt as i64);
                self.write(i.rd(), overflow(sum)? as u64)
            }
            0x2D => self.write(i.rd(), rs.wrapping_add(rt)),
            0x2E => {
                let difference = (rs as i64).checked_sub(rt as i64);
                self.write(i.rd(), overflow(difference)? as u64)
            }
            0x2F => self.write(i.rd(), rs.wrapping_sub(rt)),
            0x30 => trap((rs as i64) >= (rt as i64)),
            0x31 => trap(rs >= rt),
            0x32 => trap((rs as i64) < (rt as i64)),
            0x33 => trap(rs < rt),
            0x34 => trap(rs == rt),
            0x36 => trap(rs != rt),
            0x38 => self.write(i.rd(), rt << sa),
            0x3A => self.write(i.rd(), rt >> sa),
            0x3B => self.write(i.rd(), ((rt as i64) >> sa) as u64),
            0x3C => self.write(i.rd(), rt << (sa + 32)),
            0x3E => self.write(i.rd(), rt >> (sa + 32)),
            0x3F => self.write(i.rd(), ((rt as i64) >> (sa + 32)) as u64),
            _ => Err(Exception::ReservedInstruction.into()),
        }
    }

    fn regimm(&mut self, i: Instruction) -> Result<(), Fault> {
        let rs = self.gpr[i.rs()];
        let immediate = i.signed_immediate();
        let negative = (rs as i64) < 0;
        match i.rt() {
            0x00 => self.branch(negative, i),
            0x01 => self.branch(!negative, i),
            0x02 => self.branch_likely(negative, i),
            0x03 => self.branch_likely(!negative, i),
            0x08 => trap((rs as i64) >= (immediate as i64)),
            0x09 => trap(rs >= immediate),
            0x0A => trap((rs as i64) < (immediate as i64)),
            0x0B => trap(rs < immediate),
            0x0C => trap(rs == immediate),
            0x0E => trap(rs != immediate),
            0x10 => self.branch_and_link(negative, i, false),
            0x11 => self.branch_and_link(!negative, i, false),
            0x12 => self.branch_and_link(negative, i, true),
            0x13 => self.branch_and_link(!negative, i, true),
            _ => Err(Exception::ReservedInstruction.into()),
        }
    }

    fn cop0_instruction(&mut self, i: Instruction) -> Result<(), Fault> {
        match i.rs() {
            0x00 => self.write(i.rt(), sign_extend_word(self.cop0.read(i.rd()))),
            0x01 => self.write(i.rt(), self.cop0.read(i.rd())),
            0x04 => {
                self.write_cop0(i.rd(), sign_extend_word(self.gpr[i.rt()]));
                Ok(())
            }
            0x05 => {
                self.write_cop0(i.rd(), self.gpr[i.rt()]);
                Ok(())
            }
            0x10..=0x1F => {
                match i.funct() {
                    0x01 => self.tlb_read(),
                    0x02 => self.tlb_write(self.cop0.read(INDEX)),
                    0x06 => self.tlb_write(self.cop0.read(RANDOM)),
                    0x08 => self.tlb_probe(),
                    0x18 => self.return_from_exception(),
                    _ => {}
                }
                Ok(())
            }
            _ => Err(Exception::ReservedInstruction.into()),
        }
    }

    fn write_cop0(&mut self, index: usize, value: u64) {
        if index == ENTRY_HI {
            self.pages.clear();
        }
        self.cop0.write(index, value);
    }

    fn tlb_read(&mut self) {
        self.pages.clear();
        let entry = self.tlb.read(self.cop0.read(INDEX));
        self.cop0.set(PAGE_MASK, entry.page_mask);
        self.cop0.set(ENTRY_HI, entry.entry_hi);
        self.cop0.set(ENTRY_LO0, entry.entry_lo0);
        self.cop0.set(ENTRY_LO1, entry.entry_lo1);
    }

    fn tlb_write(&mut self, index: u64) {
        let entry = Entry {
            page_mask: self.cop0.read(PAGE_MASK),
            entry_hi: self.cop0.read(ENTRY_HI),
            entry_lo0: self.cop0.read(ENTRY_LO0),
            entry_lo1: self.cop0.read(ENTRY_LO1),
        };
        self.tlb.write(index, entry);
        self.pages.clear();
    }

    fn tlb_probe(&mut self) {
        let index = match self.tlb.probe(self.cop0.read(ENTRY_HI)) {
            Some(index) => index as u64,
            None => INDEX_PROBE_FAILURE | self.cop0.read(INDEX) & !INDEX_PROBE_FAILURE,
        };
        self.cop0.set(INDEX, index);
    }

    fn return_from_exception(&mut self) {
        let status = self.cop0.read(STATUS);
        let target = if status & STATUS_ERL != 0 {
            self.cop0.set(STATUS, status & !STATUS_ERL);
            self.cop0.read(ERROR_EPC)
        } else {
            self.cop0.set(STATUS, status & !STATUS_EXL);
            self.cop0.read(EPC)
        };
        self.pc = target;
        self.next_pc = target.wrapping_add(4);
        self.ll_bit = false;
    }

    pub(super) fn write(&mut self, register: usize, value: u64) -> Result<(), Fault> {
        self.gpr[register] = value;
        Ok(())
    }

    fn link(&self) -> u64 {
        self.pc.wrapping_add(4)
    }

    fn jump_target(&self, i: Instruction) -> u64 {
        (self.pc & 0xFFFF_FFFF_F000_0000) | i.target()
    }

    fn jump(&mut self, target: u64) {
        self.next_pc = target;
        self.delay_slot = true;
    }

    pub(super) fn branch(&mut self, taken: bool, i: Instruction) -> Result<(), Fault> {
        if taken {
            self.next_pc = self.pc.wrapping_add(i.signed_immediate() << 2);
            self.spinning = self.next_pc == self.pc.wrapping_sub(4);
        }
        self.delay_slot = true;
        Ok(())
    }

    pub(super) fn branch_likely(&mut self, taken: bool, i: Instruction) -> Result<(), Fault> {
        if taken {
            return self.branch(true, i);
        }
        self.pc = self.next_pc;
        self.next_pc = self.pc.wrapping_add(4);
        Ok(())
    }

    fn branch_and_link(&mut self, taken: bool, i: Instruction, likely: bool) -> Result<(), Fault> {
        self.gpr[LINK] = self.link();
        if likely {
            self.branch_likely(taken, i)
        } else {
            self.branch(taken, i)
        }
    }

    pub(super) fn data_address(
        &mut self,
        i: Instruction,
        size: u64,
        store: bool,
    ) -> Result<u32, Fault> {
        let address = self.gpr[i.rs()].wrapping_add(i.signed_immediate());
        let physical = self.physical(address, size, store)?;
        if physical_address(address as u32).is_none() {
            let writable = store || self.tlb.writable(address, self.cop0.read(ENTRY_HI));
            self.pages.fill(address as u32, physical, writable);
            self.mapped_access = true;
        }
        self.stall += self.caches.access(address, physical, size, store);
        Ok(physical)
    }

    fn cache_operation(&mut self, i: Instruction) -> Result<(), Fault> {
        let address = self.gpr[i.rs()].wrapping_add(i.signed_immediate());
        if let Ok(physical) = self.physical(address, 1, false) {
            self.stall += self.caches.operate(i.rt() as u32, address, physical);
        }
        Ok(())
    }

    fn link_load(&mut self, address: u32) {
        self.ll_bit = true;
        self.cop0.set(LLADDR, u64::from(address >> 4));
    }

    fn load_left(&mut self, bus: &Bus, i: Instruction, size: u64) -> Result<(), Fault> {
        let (_, shift, memory) = self.unaligned(bus, i, size, false)?;
        let kept = self.gpr[i.rt()] & ((1 << shift) - 1);
        self.write(i.rt(), resize((memory << shift) | kept, size))
    }

    fn load_right(&mut self, bus: &Bus, i: Instruction, size: u64) -> Result<(), Fault> {
        let (_, left, memory) = self.unaligned(bus, i, size, false)?;
        let shift = size * 8 - 8 - left;
        let loaded = width_mask(size) >> shift;
        let kept = self.gpr[i.rt()] & width_mask(size) & !loaded;
        self.write(i.rt(), resize((memory >> shift) | kept, size))
    }

    fn store_left(&mut self, bus: &mut Bus, i: Instruction, size: u64) -> Result<(), Fault> {
        let (aligned, shift, memory) = self.unaligned(bus, i, size, true)?;
        let register = self.gpr[i.rt()] & width_mask(size);
        let value = (memory & !(width_mask(size) >> shift)) | (register >> shift);
        store(bus, aligned, value, size);
        Ok(())
    }

    fn store_right(&mut self, bus: &mut Bus, i: Instruction, size: u64) -> Result<(), Fault> {
        let (aligned, left, memory) = self.unaligned(bus, i, size, true)?;
        let shift = size * 8 - 8 - left;
        let register = self.gpr[i.rt()] & width_mask(size);
        let value = ((register << shift) & width_mask(size)) | (memory & ((1 << shift) - 1));
        store(bus, aligned, value, size);
        Ok(())
    }

    fn unaligned(
        &mut self,
        bus: &Bus,
        i: Instruction,
        size: u64,
        store: bool,
    ) -> Result<(u32, u64, u64), Fault> {
        let address = self.gpr[i.rs()].wrapping_add(i.signed_immediate());
        let offset = address % size;
        let aligned = self.physical(address - offset, size, store)?;
        self.stall += self.caches.access(address - offset, aligned, size, store);
        let memory = if size == 4 {
            u64::from(bus.read_u32(aligned))
        } else {
            bus.read_u64(aligned)
        };
        Ok((aligned, offset * 8, memory))
    }

    fn set_hi_lo_words(&mut self, product: u64) {
        self.lo = sign_extend_word(product);
        self.hi = sign_extend_word(product >> 32);
    }

    fn divide_words(&mut self, dividend: i32, divisor: i32) {
        if divisor == 0 {
            self.lo = if dividend < 0 { 1 } else { u64::MAX };
            self.hi = dividend as i64 as u64;
        } else {
            self.lo = dividend.wrapping_div(divisor) as i64 as u64;
            self.hi = dividend.wrapping_rem(divisor) as i64 as u64;
        }
    }

    fn divide_unsigned_words(&mut self, dividend: u32, divisor: u32) {
        match (dividend.checked_div(divisor), dividend.checked_rem(divisor)) {
            (Some(quotient), Some(remainder)) => {
                self.lo = sign_extend_word(u64::from(quotient));
                self.hi = sign_extend_word(u64::from(remainder));
            }
            _ => {
                self.lo = u64::MAX;
                self.hi = sign_extend_word(u64::from(dividend));
            }
        }
    }

    fn divide_doublewords(&mut self, dividend: i64, divisor: i64) {
        if divisor == 0 {
            self.lo = if dividend < 0 { 1 } else { u64::MAX };
            self.hi = dividend as u64;
        } else {
            self.lo = dividend.wrapping_div(divisor) as u64;
            self.hi = dividend.wrapping_rem(divisor) as u64;
        }
    }

    fn divide_unsigned_doublewords(&mut self, dividend: u64, divisor: u64) {
        match (dividend.checked_div(divisor), dividend.checked_rem(divisor)) {
            (Some(quotient), Some(remainder)) => {
                self.lo = quotient;
                self.hi = remainder;
            }
            _ => {
                self.lo = u64::MAX;
                self.hi = dividend;
            }
        }
    }
}

fn overflow<T>(value: Option<T>) -> Result<T, Fault> {
    value.ok_or(Exception::Overflow.into())
}

fn trap(condition: bool) -> Result<(), Fault> {
    if condition {
        Err(Exception::Trap.into())
    } else {
        Ok(())
    }
}

fn width_mask(size: u64) -> u64 {
    if size == 8 { u64::MAX } else { WORD_MASK }
}

fn resize(value: u64, size: u64) -> u64 {
    if size == 4 {
        sign_extend_word(value)
    } else {
        value
    }
}

fn store(bus: &mut Bus, address: u32, value: u64, size: u64) {
    if size == 4 {
        bus.write_u32(address, value as u32);
    } else {
        bus.write_u64(address, value);
    }
}
