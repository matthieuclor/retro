use super::{BYTES, STATE, STRIDE, Translator};
use crate::{
    recompiler::wasm::{Op, simd::*},
    rsp::{
        ACCUMULATOR_OFFSET, BROADCAST, Decoded, Op as Rsp, VCC_OFFSET, VCE_OFFSET, VCO_OFFSET,
        VPR_OFFSET,
    },
};

const SOURCE: usize = 0;
const TARGET: usize = 1;
const RESULT: usize = 2;
const LOW: usize = 3;
const HIGH: usize = 4;
const MASK: usize = 5;
const ACCUMULATORS: usize = 6;
const ADDRESS_MASK: i32 = 0xFFF;
const WORD_MASK: i32 = 0xFFC;
const QUAD_MASK: i32 = 15;
const PACKED_MASK: i32 = 7;
const OLD_SHIFT: i64 = 32;
const ENTRY_BYTES: i32 = 8;
const SWAP_PAIRS: [u8; 16] = [1, 0, 3, 2, 5, 4, 7, 6, 9, 8, 11, 10, 13, 12, 15, 14];
const MIDDLE_WORDS: [u8; 16] = [2, 3, 4, 5, 10, 11, 12, 13, 18, 19, 20, 21, 26, 27, 28, 29];
const HALVES: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 16, 17, 18, 19, 20, 21, 22, 23];
const LOW_FLAGS: [u16; 8] = [1, 2, 4, 8, 16, 32, 64, 128];
const HIGH_FLAGS: [u16; 8] = [256, 512, 1024, 2048, 4096, 8192, 16384, 32768];
const BYTE_PAIRS_32: i32 = 0x00FF_00FF;
const BYTE_PAIRS_64: i64 = 0x00FF_00FF_00FF_00FF;

pub(super) const VECTORS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Product {
    Rounded,
    Doubled,
    Low,
    Mixed,
    Swapped,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clamp {
    Signed,
    Unsigned,
    Low,
    Middle,
    Bounded,
}

fn lanes16(values: [u16; 8]) -> [u8; 16] {
    let mut bytes = [0; 16];
    for (chunk, value) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(values) {
        *chunk = value.to_le_bytes();
    }
    bytes
}

fn splat32(value: i32) -> [u8; 16] {
    let mut bytes = [0; 16];
    for chunk in bytes.as_chunks_mut::<4>().0 {
        *chunk = value.to_le_bytes();
    }
    bytes
}

fn splat64(value: i64) -> [u8; 16] {
    let mut bytes = [0; 16];
    for chunk in bytes.as_chunks_mut::<8>().0 {
        *chunk = value.to_le_bytes();
    }
    bytes
}

fn gather(offset: u8) -> [u8; 16] {
    let mut pattern = [0; 16];
    for (lane, start) in [0, 8, 16, 24].into_iter().enumerate() {
        pattern[2 * lane] = start + offset;
        pattern[2 * lane + 1] = start + offset + 1;
    }
    pattern
}

fn low_merge(pair: usize) -> [u8; 16] {
    let value = 16 + 4 * pair as u8;
    [
        value,
        value + 1,
        2,
        3,
        4,
        5,
        6,
        7,
        value + 2,
        value + 3,
        10,
        11,
        12,
        13,
        14,
        15,
    ]
}

fn broadcast(element: u32) -> [u8; 16] {
    let mut pattern = [0; 16];
    for (lane, &source) in BROADCAST[element as usize % 16].iter().enumerate() {
        pattern[2 * lane] = 2 * source as u8;
        pattern[2 * lane + 1] = 2 * source as u8 + 1;
    }
    pattern
}

fn vpr(register: usize) -> u32 {
    VPR_OFFSET + 16 * register as u32
}

fn accumulator(pair: usize) -> u32 {
    ACCUMULATOR_OFFSET + 16 * pair as u32
}

impl Translator<'_> {
    pub(super) fn vector(&mut self, d: &Decoded) -> bool {
        match d.op {
            Rsp::Vmulf => self.multiply(d, Product::Rounded, false, Clamp::Signed),
            Rsp::Vmulu => self.multiply(d, Product::Rounded, false, Clamp::Unsigned),
            Rsp::Vmudl => self.multiply(d, Product::Low, false, Clamp::Low),
            Rsp::Vmudm => self.multiply(d, Product::Mixed, false, Clamp::Middle),
            Rsp::Vmudn => self.multiply(d, Product::Swapped, false, Clamp::Low),
            Rsp::Vmudh => self.multiply(d, Product::High, false, Clamp::Signed),
            Rsp::Vmacf => self.multiply(d, Product::Doubled, true, Clamp::Signed),
            Rsp::Vmacu => self.multiply(d, Product::Doubled, true, Clamp::Unsigned),
            Rsp::Vmadl => self.multiply(d, Product::Low, true, Clamp::Bounded),
            Rsp::Vmadm => self.multiply(d, Product::Mixed, true, Clamp::Signed),
            Rsp::Vmadn => self.multiply(d, Product::Swapped, true, Clamp::Bounded),
            Rsp::Vmadh => self.multiply(d, Product::High, true, Clamp::Signed),
            Rsp::Vadd => self.add(d, false),
            Rsp::Vsub => self.add(d, true),
            Rsp::Vabs => self.absolute(d),
            Rsp::Vaddc => self.add_carry(d),
            Rsp::Vsubc => self.subtract_carry(d),
            Rsp::Vsar => self.read_accumulator(d),
            Rsp::Vlt | Rsp::Veq | Rsp::Vne | Rsp::Vge => self.compare(d),
            Rsp::Vcl => self.clip_low(d),
            Rsp::Vch => self.clip_high(d),
            Rsp::Vcr => self.clip_ones(d),
            Rsp::Vmrg => self.merge(d),
            Rsp::Vand | Rsp::Vnand | Rsp::Vor | Rsp::Vnor | Rsp::Vxor | Rsp::Vnxor => {
                self.bitwise(d);
            }
            Rsp::Vmov => self.single_lane(d),
            _ => return false,
        }
        true
    }

    fn get(&mut self, local: usize) -> &mut Self {
        let local = self.vectors[local];
        self.ops(&[Op::LocalGet(local)])
    }

    fn set(&mut self, local: usize) -> &mut Self {
        let local = self.vectors[local];
        self.ops(&[Op::LocalSet(local)])
    }

    fn simd(&mut self, opcodes: &[u32]) -> &mut Self {
        for &opcode in opcodes {
            self.function.emit(Op::Simd(opcode));
        }
        self
    }

    fn operands(&mut self, d: &Decoded) {
        self.ops(&[Op::LocalGet(STATE), Op::V128Load(vpr(d.rd()))])
            .set(SOURCE);
        self.ops(&[Op::LocalGet(STATE), Op::V128Load(vpr(d.rt()))]);
        if d.element >= 2 {
            let target = self.vectors[TARGET];
            self.ops(&[
                Op::LocalTee(target),
                Op::LocalGet(target),
                Op::I8x16Shuffle(broadcast(d.element)),
            ]);
        }
        self.set(TARGET);
    }

    fn write(&mut self, d: &Decoded) {
        self.ops(&[Op::LocalGet(STATE)])
            .get(RESULT)
            .ops(&[Op::V128Store(vpr(d.sa()))]);
    }

    fn set_low(&mut self, values: usize) {
        for pair in 0..4 {
            self.ops(&[
                Op::LocalGet(STATE),
                Op::LocalGet(STATE),
                Op::V128Load(accumulator(pair)),
            ])
            .get(values)
            .ops(&[
                Op::I8x16Shuffle(low_merge(pair)),
                Op::V128Store(accumulator(pair)),
            ]);
        }
    }

    fn flags(&mut self, offset: u32, high: bool) {
        let bits = lanes16(if high { HIGH_FLAGS } else { LOW_FLAGS });
        let load = if offset == VCE_OFFSET {
            Op::I32Load8U(offset)
        } else {
            Op::I32Load16U(offset)
        };
        self.ops(&[Op::LocalGet(STATE), load])
            .simd(&[I16X8_SPLAT])
            .ops(&[Op::V128Const(bits)])
            .simd(&[V128_AND])
            .ops(&[Op::V128Const(bits)])
            .simd(&[I16X8_EQ]);
    }

    fn clear(&mut self, offset: u32) {
        let store = if offset == VCE_OFFSET {
            Op::I32Store8(offset)
        } else {
            Op::I32Store16(offset)
        };
        self.ops(&[Op::LocalGet(STATE), Op::I32Const(0), store]);
    }

    fn store_flags(
        &mut self,
        offset: u32,
        low: impl FnOnce(&mut Self),
        high: impl FnOnce(&mut Self),
    ) {
        self.ops(&[Op::LocalGet(STATE)]);
        low(self);
        self.simd(&[I16X8_BITMASK]);
        high(self);
        self.simd(&[I16X8_BITMASK]).ops(&[
            Op::I32Const(8),
            Op::I32Shl,
            Op::I32Or,
            Op::I32Store16(offset),
        ]);
    }

    fn multiply(&mut self, d: &Decoded, product: Product, accumulate: bool, clamp: Clamp) {
        self.operands(d);
        for (local, high) in [(LOW, false), (HIGH, true)] {
            self.get(SOURCE);
            match product {
                Product::Rounded | Product::Doubled | Product::High => {
                    self.get(TARGET).simd(&[if high {
                        I32X4_EXTMUL_HIGH_I16X8_S
                    } else {
                        I32X4_EXTMUL_LOW_I16X8_S
                    }]);
                }
                Product::Low => {
                    self.get(TARGET)
                        .simd(&[if high {
                            I32X4_EXTMUL_HIGH_I16X8_U
                        } else {
                            I32X4_EXTMUL_LOW_I16X8_U
                        }])
                        .ops(&[Op::I32Const(16)])
                        .simd(&[I32X4_SHR_U]);
                }
                Product::Mixed | Product::Swapped => {
                    let signed = if high {
                        I32X4_EXTEND_HIGH_I16X8_S
                    } else {
                        I32X4_EXTEND_LOW_I16X8_S
                    };
                    let unsigned = if high {
                        I32X4_EXTEND_HIGH_I16X8_U
                    } else {
                        I32X4_EXTEND_LOW_I16X8_U
                    };
                    let (first, second) = if product == Product::Mixed {
                        (signed, unsigned)
                    } else {
                        (unsigned, signed)
                    };
                    self.simd(&[first]).get(TARGET).simd(&[second, I32X4_MUL]);
                }
            }
            self.set(local);
        }
        for pair in 0..4 {
            self.ops(&[Op::LocalGet(STATE)])
                .get(if pair < 2 { LOW } else { HIGH })
                .simd(&[if pair % 2 == 0 {
                    I64X2_EXTEND_LOW_I32X4_S
                } else {
                    I64X2_EXTEND_HIGH_I32X4_S
                }]);
            match product {
                Product::Rounded | Product::Doubled => {
                    self.ops(&[Op::I32Const(1)]).simd(&[I64X2_SHL]);
                }
                Product::High => {
                    self.ops(&[Op::I32Const(16)]).simd(&[I64X2_SHL]);
                }
                _ => {}
            }
            if product == Product::Rounded {
                self.ops(&[Op::V128Const(splat64(0x8000))])
                    .simd(&[I64X2_ADD]);
            }
            if accumulate {
                self.ops(&[Op::LocalGet(STATE), Op::V128Load(accumulator(pair))])
                    .simd(&[I64X2_ADD]);
            }
            let local = self.vectors[ACCUMULATORS + pair];
            self.ops(&[Op::I32Const(16)])
                .simd(&[I64X2_SHL])
                .ops(&[Op::I32Const(16)])
                .simd(&[I64X2_SHR_S])
                .ops(&[Op::LocalTee(local), Op::V128Store(accumulator(pair))]);
        }
        self.clamp(clamp);
        self.set(RESULT);
        self.write(d);
    }

    fn middle_words(&mut self, first: usize) {
        self.get(ACCUMULATORS + first)
            .get(ACCUMULATORS + first + 1)
            .ops(&[Op::I8x16Shuffle(MIDDLE_WORDS)]);
    }

    fn halves(&mut self, offset: u8) {
        self.get(ACCUMULATORS)
            .get(ACCUMULATORS + 1)
            .ops(&[Op::I8x16Shuffle(gather(offset))])
            .get(ACCUMULATORS + 2)
            .get(ACCUMULATORS + 3)
            .ops(&[Op::I8x16Shuffle(gather(offset)), Op::I8x16Shuffle(HALVES)]);
    }

    fn clamp(&mut self, clamp: Clamp) {
        match clamp {
            Clamp::Signed => {
                self.middle_words(0);
                self.middle_words(2);
                self.simd(&[I16X8_NARROW_I32X4_S]);
            }
            Clamp::Unsigned => {
                self.middle_words(0);
                self.middle_words(2);
                let result = self.vectors[RESULT];
                self.simd(&[I16X8_NARROW_I32X4_U])
                    .ops(&[Op::LocalTee(result), Op::LocalGet(result), Op::I32Const(15)])
                    .simd(&[I16X8_SHR_S, V128_OR]);
            }
            Clamp::Low => self.halves(0),
            Clamp::Middle => self.halves(2),
            Clamp::Bounded => {
                self.middle_words(0);
                self.set(LOW);
                self.middle_words(2);
                self.set(HIGH);
                for local in [LOW, HIGH] {
                    self.get(local)
                        .ops(&[Op::V128Const(splat32(0x7FFF))])
                        .simd(&[I32X4_GT_S]);
                }
                self.simd(&[I16X8_NARROW_I32X4_S]).set(MASK);
                self.halves(0);
                for local in [LOW, HIGH] {
                    self.get(local)
                        .ops(&[Op::V128Const(splat32(-0x8000))])
                        .simd(&[I32X4_LT_S]);
                }
                self.simd(&[I16X8_NARROW_I32X4_S])
                    .get(MASK)
                    .simd(&[V128_OR, V128_ANDNOT])
                    .get(MASK)
                    .simd(&[V128_OR]);
            }
        }
    }

    fn finish(&mut self, d: &Decoded) {
        self.set(RESULT);
        self.set_low(RESULT);
        self.write(d);
    }

    fn add(&mut self, d: &Decoded, subtract: bool) {
        self.operands(d);
        self.flags(VCO_OFFSET, false);
        self.set(MASK);
        let (narrow, carry) = if subtract {
            (I16X8_SUB, I16X8_ADD)
        } else {
            (I16X8_ADD, I16X8_SUB)
        };
        self.get(SOURCE)
            .get(TARGET)
            .simd(&[narrow])
            .get(MASK)
            .simd(&[carry])
            .set(RESULT);
        self.set_low(RESULT);
        let (wide, wide_carry) = if subtract {
            (I32X4_SUB, I32X4_ADD)
        } else {
            (I32X4_ADD, I32X4_SUB)
        };
        for extend in [I32X4_EXTEND_LOW_I16X8_S, I32X4_EXTEND_HIGH_I16X8_S] {
            self.get(SOURCE)
                .simd(&[extend])
                .get(TARGET)
                .simd(&[extend, wide])
                .get(MASK)
                .simd(&[extend, wide_carry]);
        }
        self.simd(&[I16X8_NARROW_I32X4_S]).set(RESULT);
        self.write(d);
        self.clear(VCO_OFFSET);
    }

    fn zero(&mut self) -> &mut Self {
        self.ops(&[Op::V128Const([0; 16])])
    }

    fn absolute(&mut self, d: &Decoded) {
        self.operands(d);
        self.get(SOURCE).zero().simd(&[I16X8_LT_S]).set(MASK);
        self.get(TARGET)
            .get(SOURCE)
            .zero()
            .simd(&[I16X8_EQ, V128_ANDNOT])
            .set(LOW);
        self.zero()
            .get(TARGET)
            .simd(&[I16X8_SUB])
            .get(LOW)
            .get(MASK)
            .simd(&[V128_BITSELECT])
            .set(RESULT);
        self.set_low(RESULT);
        self.zero()
            .get(TARGET)
            .simd(&[I16X8_SUB_SAT_S])
            .get(LOW)
            .get(MASK)
            .simd(&[V128_BITSELECT])
            .set(RESULT);
        self.write(d);
    }

    fn add_carry(&mut self, d: &Decoded) {
        self.operands(d);
        self.get(SOURCE).get(TARGET).simd(&[I16X8_ADD]).set(RESULT);
        self.ops(&[Op::LocalGet(STATE)])
            .get(RESULT)
            .get(SOURCE)
            .simd(&[I16X8_LT_U, I16X8_BITMASK])
            .ops(&[Op::I32Store16(VCO_OFFSET)]);
        self.set_low(RESULT);
        self.write(d);
    }

    fn subtract_carry(&mut self, d: &Decoded) {
        self.operands(d);
        self.get(SOURCE).get(TARGET).simd(&[I16X8_SUB]).set(RESULT);
        self.store_flags(
            VCO_OFFSET,
            |t| {
                t.get(SOURCE).get(TARGET).simd(&[I16X8_LT_U]);
            },
            |t| {
                t.get(SOURCE).get(TARGET).simd(&[I16X8_NE]);
            },
        );
        self.set_low(RESULT);
        self.write(d);
    }

    fn read_accumulator(&mut self, d: &Decoded) {
        match d.element {
            8..=10 => {
                for pair in 0..4 {
                    self.ops(&[Op::LocalGet(STATE), Op::V128Load(accumulator(pair))])
                        .set(ACCUMULATORS + pair);
                }
                self.halves(2 * (10 - d.element as u8));
            }
            _ => {
                self.zero();
            }
        }
        self.set(RESULT);
        self.write(d);
    }

    fn compare(&mut self, d: &Decoded) {
        self.operands(d);
        self.flags(VCO_OFFSET, false);
        self.set(LOW);
        self.flags(VCO_OFFSET, true);
        self.set(HIGH);
        self.get(SOURCE).get(TARGET).simd(&[I16X8_EQ]).set(MASK);
        match d.op {
            Rsp::Vlt => {
                self.get(SOURCE)
                    .get(TARGET)
                    .simd(&[I16X8_LT_S])
                    .get(MASK)
                    .get(LOW)
                    .simd(&[V128_AND])
                    .get(HIGH)
                    .simd(&[V128_AND, V128_OR]);
            }
            Rsp::Veq => {
                self.get(MASK).get(HIGH).simd(&[V128_ANDNOT]);
            }
            Rsp::Vne => {
                self.get(SOURCE)
                    .get(TARGET)
                    .simd(&[I16X8_NE])
                    .get(HIGH)
                    .simd(&[V128_OR]);
            }
            _ => {
                self.get(SOURCE)
                    .get(TARGET)
                    .simd(&[I16X8_GT_S])
                    .get(MASK)
                    .get(LOW)
                    .get(HIGH)
                    .simd(&[V128_AND, V128_ANDNOT, V128_OR]);
            }
        }
        self.set(MASK);
        self.get(SOURCE)
            .get(TARGET)
            .get(MASK)
            .simd(&[V128_BITSELECT])
            .set(RESULT);
        self.ops(&[Op::LocalGet(STATE)])
            .get(MASK)
            .simd(&[I16X8_BITMASK])
            .ops(&[Op::I32Store16(VCC_OFFSET)]);
        self.clear(VCO_OFFSET);
        self.set_low(RESULT);
        self.write(d);
    }

    fn merge(&mut self, d: &Decoded) {
        self.operands(d);
        self.get(SOURCE).get(TARGET);
        self.flags(VCC_OFFSET, false);
        self.simd(&[V128_BITSELECT]);
        self.clear(VCO_OFFSET);
        self.finish(d);
    }

    fn bitwise(&mut self, d: &Decoded) {
        self.operands(d);
        self.get(SOURCE).get(TARGET);
        match d.op {
            Rsp::Vand => self.simd(&[V128_AND]),
            Rsp::Vnand => self.simd(&[V128_AND, V128_NOT]),
            Rsp::Vor => self.simd(&[V128_OR]),
            Rsp::Vnor => self.simd(&[V128_OR, V128_NOT]),
            Rsp::Vxor => self.simd(&[V128_XOR]),
            _ => self.simd(&[V128_XOR, V128_NOT]),
        };
        self.finish(d);
    }

    fn single_lane(&mut self, d: &Decoded) {
        self.operands(d);
        self.set_low(TARGET);
        let lane = (d.rd() & 7) as u8;
        self.ops(&[Op::LocalGet(STATE), Op::V128Load(vpr(d.sa()))])
            .get(TARGET)
            .ops(&[Op::I16x8ExtractLaneU(lane), Op::I16x8ReplaceLane(lane)])
            .set(RESULT);
        self.write(d);
    }

    fn signs(&mut self) {
        self.get(SOURCE)
            .get(TARGET)
            .simd(&[V128_XOR])
            .zero()
            .simd(&[I16X8_LT_S])
            .set(MASK);
        self.get(TARGET)
            .zero()
            .simd(&[I16X8_LT_S])
            .set(ACCUMULATORS);
    }

    fn clip_high(&mut self, d: &Decoded) {
        self.operands(d);
        self.signs();
        self.get(SOURCE).get(TARGET).simd(&[I16X8_ADD]).set(LOW);
        self.get(SOURCE).get(TARGET).simd(&[I16X8_SUB]).set(HIGH);
        self.get(LOW)
            .zero()
            .simd(&[I16X8_GT_S, V128_NOT])
            .set(ACCUMULATORS + 1);
        self.get(HIGH)
            .zero()
            .simd(&[I16X8_GE_S])
            .set(ACCUMULATORS + 2);
        self.store_flags(
            VCC_OFFSET,
            |t| {
                t.get(ACCUMULATORS + 1)
                    .get(ACCUMULATORS)
                    .get(MASK)
                    .simd(&[V128_BITSELECT]);
            },
            |t| {
                t.get(ACCUMULATORS)
                    .get(ACCUMULATORS + 2)
                    .get(MASK)
                    .simd(&[V128_BITSELECT]);
            },
        );
        let ones = [0xFF; 16];
        self.store_flags(
            VCO_OFFSET,
            |t| {
                t.get(MASK);
            },
            |t| {
                t.get(LOW)
                    .zero()
                    .simd(&[I16X8_EQ])
                    .get(LOW)
                    .ops(&[Op::V128Const(ones)])
                    .simd(&[I16X8_EQ, V128_OR])
                    .get(HIGH)
                    .zero()
                    .simd(&[I16X8_EQ])
                    .get(MASK)
                    .simd(&[V128_BITSELECT, V128_NOT]);
            },
        );
        self.ops(&[Op::LocalGet(STATE)])
            .get(LOW)
            .ops(&[Op::V128Const(ones)])
            .simd(&[I16X8_EQ])
            .get(MASK)
            .simd(&[V128_AND, I16X8_BITMASK])
            .ops(&[Op::I32Store8(VCE_OFFSET)]);
        self.zero()
            .get(TARGET)
            .simd(&[I16X8_SUB])
            .get(SOURCE)
            .get(ACCUMULATORS + 1)
            .simd(&[V128_BITSELECT])
            .get(TARGET)
            .get(SOURCE)
            .get(ACCUMULATORS + 2)
            .simd(&[V128_BITSELECT])
            .get(MASK)
            .simd(&[V128_BITSELECT]);
        self.finish(d);
    }

    fn clip_ones(&mut self, d: &Decoded) {
        self.operands(d);
        self.signs();
        self.get(SOURCE)
            .get(TARGET)
            .simd(&[I16X8_ADD])
            .zero()
            .simd(&[I16X8_LT_S])
            .set(ACCUMULATORS + 1);
        self.get(SOURCE)
            .get(TARGET)
            .simd(&[I16X8_SUB])
            .zero()
            .simd(&[I16X8_GE_S])
            .set(ACCUMULATORS + 2);
        self.store_flags(
            VCC_OFFSET,
            |t| {
                t.get(ACCUMULATORS + 1)
                    .get(ACCUMULATORS)
                    .get(MASK)
                    .simd(&[V128_BITSELECT]);
            },
            |t| {
                t.get(ACCUMULATORS)
                    .get(ACCUMULATORS + 2)
                    .get(MASK)
                    .simd(&[V128_BITSELECT]);
            },
        );
        self.clear(VCO_OFFSET);
        self.clear(VCE_OFFSET);
        self.get(TARGET)
            .simd(&[V128_NOT])
            .get(SOURCE)
            .get(ACCUMULATORS + 1)
            .simd(&[V128_BITSELECT])
            .get(TARGET)
            .get(SOURCE)
            .get(ACCUMULATORS + 2)
            .simd(&[V128_BITSELECT])
            .get(MASK)
            .simd(&[V128_BITSELECT]);
        self.finish(d);
    }

    fn clip_low(&mut self, d: &Decoded) {
        self.operands(d);
        self.flags(VCO_OFFSET, false);
        self.set(ACCUMULATORS);
        self.flags(VCO_OFFSET, true);
        self.set(ACCUMULATORS + 1);
        self.flags(VCE_OFFSET, false);
        self.set(ACCUMULATORS + 2);
        self.get(SOURCE).get(TARGET).simd(&[I16X8_ADD]).set(MASK);
        self.get(MASK)
            .zero()
            .simd(&[I16X8_EQ])
            .get(MASK)
            .get(SOURCE)
            .simd(&[I16X8_LT_U])
            .set(MASK);
        let zero = self.vectors[RESULT];
        self.ops(&[Op::LocalTee(zero)]);
        self.get(MASK)
            .simd(&[V128_OR])
            .ops(&[Op::LocalGet(zero)])
            .get(MASK)
            .simd(&[V128_AND])
            .get(ACCUMULATORS + 2)
            .simd(&[V128_BITSELECT])
            .set(ACCUMULATORS + 3);
        self.get(ACCUMULATORS + 3);
        self.flags(VCC_OFFSET, false);
        self.get(ACCUMULATORS)
            .get(ACCUMULATORS + 1)
            .simd(&[V128_ANDNOT, V128_BITSELECT])
            .set(LOW);
        self.get(SOURCE).get(TARGET).simd(&[I16X8_GE_U]);
        self.flags(VCC_OFFSET, true);
        self.get(ACCUMULATORS)
            .get(ACCUMULATORS + 1)
            .simd(&[V128_OR, V128_NOT, V128_BITSELECT])
            .set(HIGH);
        self.store_flags(
            VCC_OFFSET,
            |t| {
                t.get(LOW);
            },
            |t| {
                t.get(HIGH);
            },
        );
        self.clear(VCO_OFFSET);
        self.clear(VCE_OFFSET);
        self.zero()
            .get(TARGET)
            .simd(&[I16X8_SUB])
            .get(SOURCE)
            .get(LOW)
            .simd(&[V128_BITSELECT])
            .get(TARGET)
            .get(SOURCE)
            .get(HIGH)
            .simd(&[V128_BITSELECT])
            .get(ACCUMULATORS)
            .simd(&[V128_BITSELECT]);
        self.finish(d);
    }

    pub(super) fn vector_memory(&mut self, d: &Decoded, word: u32, pc: u32) -> bool {
        let e = d.element;
        let even = e.is_multiple_of(2);
        match d.op {
            Rsp::Lsv if even => self.load_swapped(d, word, pc, 2),
            Rsp::Llv if even && e <= 12 => self.load_swapped(d, word, pc, 4),
            Rsp::Ldv if even && e <= 8 => self.load_swapped(d, word, pc, 8),
            Rsp::Lqv if e == 0 => self.load_quad(d, word, pc),
            Rsp::Lpv if e == 0 => self.load_packed(d, word, pc, 8),
            Rsp::Luv if e == 0 => self.load_packed(d, word, pc, 7),
            Rsp::Ssv if even => self.store_swapped(d, word, pc, 2),
            Rsp::Slv if even && e <= 12 => self.store_swapped(d, word, pc, 4),
            Rsp::Sdv if even && e <= 8 => self.store_swapped(d, word, pc, 8),
            Rsp::Sqv if e == 0 => self.store_quad(d, word, pc),
            Rsp::Mfc2 if even => {
                let offset = vpr(d.rd()) + e;
                self.assign(d.rt(), |t| {
                    t.ops(&[Op::LocalGet(STATE), Op::I32Load16S(offset)]);
                });
            }
            Rsp::Mtc2 if even => {
                self.ops(&[Op::LocalGet(STATE)]);
                self.gpr(d.rt());
                self.ops(&[Op::I32Store16(vpr(d.rd()) + e)]);
            }
            Rsp::Cfc2 => {
                let load = match d.rd() & 3 {
                    0 => Op::I32Load16S(VCO_OFFSET),
                    1 => Op::I32Load16S(VCC_OFFSET),
                    _ => Op::I32Load8U(VCE_OFFSET),
                };
                self.assign(d.rt(), |t| {
                    t.ops(&[Op::LocalGet(STATE), load]);
                });
            }
            Rsp::Ctc2 => {
                let store = match d.rd() & 3 {
                    0 => Op::I32Store16(VCO_OFFSET),
                    1 => Op::I32Store16(VCC_OFFSET),
                    _ => Op::I32Store8(VCE_OFFSET),
                };
                self.ops(&[Op::LocalGet(STATE)]);
                self.gpr(d.rt());
                self.ops(&[store]);
            }
            _ => return false,
        }
        true
    }

    fn guarded(
        &mut self,
        d: &Decoded,
        word: u32,
        pc: u32,
        fits: impl FnOnce(&mut Self),
        fast: impl FnOnce(&mut Self),
    ) {
        self.address(d);
        fits(self);
        self.ops(&[Op::If]);
        self.ops(&[
            Op::LocalGet(self.address),
            Op::I32Const(ADDRESS_MASK),
            Op::I32And,
            Op::LocalSet(self.offset),
        ]);
        fast(self);
        self.ops(&[Op::Else]);
        self.helper(word, pc);
        self.ops(&[Op::End]);
    }

    fn within(&mut self, size: u32) {
        self.ops(&[
            Op::LocalGet(self.address),
            Op::I32Const(ADDRESS_MASK),
            Op::I32And,
            Op::I32Const(ADDRESS_MASK + 2 - size as i32),
            Op::I32LtU,
        ]);
    }

    fn aligned(&mut self, mask: i32) {
        self.ops(&[
            Op::LocalGet(self.address),
            Op::I32Const(mask),
            Op::I32And,
            Op::I32Eqz,
        ]);
    }

    fn dmem(&mut self) -> &mut Self {
        self.ops(&[Op::LocalGet(BYTES), Op::LocalGet(self.offset), Op::I32Add])
    }

    fn swap(&mut self, size: u32) {
        match size {
            2 => {
                let value = self.value;
                self.ops(&[
                    Op::LocalTee(value),
                    Op::I32Const(8),
                    Op::I32ShrU,
                    Op::LocalGet(value),
                    Op::I32Const(8),
                    Op::I32Shl,
                    Op::I32Or,
                ]);
            }
            4 => {
                let value = self.value;
                self.ops(&[
                    Op::LocalTee(value),
                    Op::I32Const(8),
                    Op::I32ShrU,
                    Op::I32Const(BYTE_PAIRS_32),
                    Op::I32And,
                    Op::LocalGet(value),
                    Op::I32Const(BYTE_PAIRS_32),
                    Op::I32And,
                    Op::I32Const(8),
                    Op::I32Shl,
                    Op::I32Or,
                ]);
            }
            _ => {
                let wide = self.wide;
                self.ops(&[
                    Op::LocalTee(wide),
                    Op::I64Const(8),
                    Op::I64ShrU,
                    Op::I64Const(BYTE_PAIRS_64),
                    Op::I64And,
                    Op::LocalGet(wide),
                    Op::I64Const(BYTE_PAIRS_64),
                    Op::I64And,
                    Op::I64Const(8),
                    Op::I64Shl,
                    Op::I64Or,
                ]);
            }
        }
    }

    fn load_swapped(&mut self, d: &Decoded, word: u32, pc: u32, size: u32) {
        let target = vpr(d.rt()) + d.element;
        self.guarded(
            d,
            word,
            pc,
            |t| t.within(size),
            |t| {
                t.ops(&[Op::LocalGet(STATE)]);
                t.dmem();
                t.ops(&[match size {
                    2 => Op::I32Load16U(0),
                    4 => Op::I32Load(0),
                    _ => Op::I64Load(0),
                }]);
                t.swap(size);
                t.ops(&[match size {
                    2 => Op::I32Store16(target),
                    4 => Op::I32Store(target),
                    _ => Op::I64Store(target),
                }]);
            },
        );
    }

    fn load_quad(&mut self, d: &Decoded, word: u32, pc: u32) {
        let target = vpr(d.rt());
        let result = self.vectors[RESULT];
        self.guarded(
            d,
            word,
            pc,
            |t| t.aligned(QUAD_MASK),
            |t| {
                t.ops(&[Op::LocalGet(STATE)]);
                t.dmem().ops(&[
                    Op::V128Load(0),
                    Op::LocalTee(result),
                    Op::LocalGet(result),
                    Op::I8x16Shuffle(SWAP_PAIRS),
                    Op::V128Store(target),
                ]);
            },
        );
    }

    fn load_packed(&mut self, d: &Decoded, word: u32, pc: u32, shift: i32) {
        let target = vpr(d.rt());
        self.guarded(
            d,
            word,
            pc,
            |t| t.aligned(PACKED_MASK),
            |t| {
                t.ops(&[Op::LocalGet(STATE)]);
                t.dmem()
                    .ops(&[Op::V128Load64Zero(0)])
                    .simd(&[I16X8_EXTEND_LOW_I8X16_U])
                    .ops(&[Op::I32Const(shift)])
                    .simd(&[I16X8_SHL])
                    .ops(&[Op::V128Store(target)]);
            },
        );
    }

    pub(super) fn journal(&mut self, offsets: &[u32]) {
        self.ops(&[Op::LocalGet(STRIDE), Op::If]);
        for &delta in offsets {
            let cursor = self.cursor;
            self.ops(&[
                Op::LocalGet(cursor),
                Op::LocalGet(self.offset),
                Op::I32Const(delta as i32),
                Op::I32Add,
                Op::I32Const(WORD_MASK),
                Op::I32And,
                Op::LocalTee(self.value),
                Op::I64ExtendI32U,
                Op::LocalGet(BYTES),
                Op::LocalGet(self.value),
                Op::I32Add,
                Op::I32Load(0),
                Op::I64ExtendI32U,
                Op::I64Const(OLD_SHIFT),
                Op::I64Shl,
                Op::I64Or,
                Op::I64Store(0),
                Op::LocalGet(cursor),
                Op::I32Const(ENTRY_BYTES),
                Op::I32Add,
                Op::LocalSet(cursor),
            ]);
        }
        self.ops(&[Op::End]);
    }

    fn store_swapped(&mut self, d: &Decoded, word: u32, pc: u32, size: u32) {
        let source = vpr(d.rt()) + d.element;
        self.guarded(
            d,
            word,
            pc,
            |t| t.within(size),
            |t| {
                t.journal(&journal_offsets(size));
                t.dmem();
                t.ops(&[
                    Op::LocalGet(STATE),
                    match size {
                        2 => Op::I32Load16U(source),
                        4 => Op::I32Load(source),
                        _ => Op::I64Load(source),
                    },
                ]);
                t.swap(size);
                t.ops(&[match size {
                    2 => Op::I32Store16(0),
                    4 => Op::I32Store(0),
                    _ => Op::I64Store(0),
                }]);
            },
        );
    }

    fn store_quad(&mut self, d: &Decoded, word: u32, pc: u32) {
        let source = vpr(d.rt());
        let result = self.vectors[RESULT];
        self.guarded(
            d,
            word,
            pc,
            |t| t.aligned(QUAD_MASK),
            |t| {
                t.journal(&journal_offsets(16));
                t.dmem().ops(&[
                    Op::LocalGet(STATE),
                    Op::V128Load(source),
                    Op::LocalTee(result),
                    Op::LocalGet(result),
                    Op::I8x16Shuffle(SWAP_PAIRS),
                    Op::V128Store(0),
                ]);
            },
        );
    }
}

pub(super) fn journal_offsets(size: u32) -> Vec<u32> {
    (0..size).step_by(4).chain([size - 1]).collect()
}
