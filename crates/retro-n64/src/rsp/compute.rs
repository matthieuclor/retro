use std::array::from_fn;

use super::{Rsp, Vector};
use crate::Instruction;

type Lanes = [u16; 8];

const RECIPROCALS: [u16; 512] = reciprocals();
const INVERSE_SQUARE_ROOTS: [u16; 512] = inverse_square_roots();

const fn reciprocals() -> [u16; 512] {
    let mut table = [u16::MAX; 512];
    let mut index = 1;
    while index < 512 {
        let quotient = (1u64 << 34) / (index as u64 + 512);
        table[index] = ((quotient + 1) >> 8) as u16;
        index += 1;
    }
    table
}

const fn inverse_square_roots() -> [u16; 512] {
    let mut table = [0; 512];
    let mut index = 0;
    while index < 512 {
        let divisor = (index as u64 + 512) >> (index % 2);
        let mut low = 1u64 << 17;
        let mut high = 1u64 << 23;
        while low < high {
            let middle = (low + high) / 2;
            if divisor * (middle + 1) * (middle + 1) >= 1 << 44 {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        table[index] = (low >> 1) as u16;
        index += 1;
    }
    table
}

fn signed(value: u16) -> i64 {
    i64::from(value as i16)
}

fn unsigned(value: u16) -> i64 {
    i64::from(value)
}

fn wrap(accumulator: i64) -> i64 {
    (accumulator << 16) >> 16
}

fn clamp_signed(accumulator: i64) -> u16 {
    (accumulator >> 16).clamp(-0x8000, 0x7FFF) as u16
}

fn clamp_unsigned(accumulator: i64) -> u16 {
    match accumulator >> 16 {
        value if value < 0 => 0,
        value if value > 0x7FFF => 0xFFFF,
        value => value as u16,
    }
}

fn clamp_low(accumulator: i64) -> u16 {
    match accumulator >> 16 {
        value if value < -0x8000 => 0,
        value if value > 0x7FFF => 0xFFFF,
        _ => accumulator as u16,
    }
}

fn low(accumulator: i64) -> u16 {
    accumulator as u16
}

fn middle(accumulator: i64) -> u16 {
    (accumulator >> 16) as u16
}

fn quantize(product: i32) -> u16 {
    ((product >> 1).clamp(-0x8000, 0x7FFF) as u16) & !15
}

fn flag(flags: u16, lane: usize) -> bool {
    flags >> lane & 1 != 0
}

fn broadcast(vector: Vector, element: u32) -> Lanes {
    let element = element as usize;
    from_fn(|lane| {
        let source = match element {
            0 | 1 => lane,
            2 | 3 => (lane & 6) | (element & 1),
            4..=7 => (lane & 4) | (element & 3),
            _ => element & 7,
        };
        vector.0[source]
    })
}

fn reciprocal(input: i32, square_root: bool) -> u32 {
    let mask = input >> 31;
    let mut data = input ^ mask;
    if input > -0x8000 {
        data -= mask;
    }
    if data == 0 {
        return 0x7FFF_FFFF;
    }
    if input == -0x8000 {
        return 0xFFFF_0000;
    }
    let shift = data.leading_zeros();
    let index = ((((data as u64) << shift) & 0x7FC0_0000) >> 22) as usize;
    let (estimate, scale) = if square_root {
        (
            INVERSE_SQUARE_ROOTS[(index & 0x1FE) | (shift as usize & 1)],
            (31 - shift) >> 1,
        )
    } else {
        (RECIPROCALS[index], 31 - shift)
    };
    (((0x10000 | u32::from(estimate)) << 14) >> scale) ^ mask as u32
}

impl Rsp {
    pub(super) fn compute(&mut self, i: Instruction) {
        let element = i.rs() as u32 & 0xF;
        let vs = i.rd();
        let vd = i.sa() as usize;
        let s = self.vpr[vs].0;
        let t = broadcast(self.vpr[i.rt()], element);
        let result = match i.funct() {
            0x00 => self.multiply(
                s,
                t,
                false,
                |s, t| signed(s) * signed(t) * 2 + 0x8000,
                clamp_signed,
            ),
            0x01 => self.multiply(
                s,
                t,
                false,
                |s, t| signed(s) * signed(t) * 2 + 0x8000,
                clamp_unsigned,
            ),
            0x02 => self.round(t, vs, |accumulator| accumulator >= 0),
            0x03 => self.multiply_quantized(s, t),
            0x04 => self.multiply(s, t, false, |s, t| (unsigned(s) * unsigned(t)) >> 16, low),
            0x05 => self.multiply(s, t, false, |s, t| signed(s) * unsigned(t), middle),
            0x06 => self.multiply(s, t, false, |s, t| unsigned(s) * signed(t), low),
            0x07 => self.multiply(
                s,
                t,
                false,
                |s, t| (signed(s) * signed(t)) << 16,
                clamp_signed,
            ),
            0x08 => self.multiply(s, t, true, |s, t| signed(s) * signed(t) * 2, clamp_signed),
            0x09 => self.multiply(s, t, true, |s, t| signed(s) * signed(t) * 2, clamp_unsigned),
            0x0A => self.round(t, vs, |accumulator| accumulator < 0),
            0x0B => self.accumulate_quantized(),
            0x0C => self.multiply(
                s,
                t,
                true,
                |s, t| (unsigned(s) * unsigned(t)) >> 16,
                clamp_low,
            ),
            0x0D => self.multiply(s, t, true, |s, t| signed(s) * unsigned(t), clamp_signed),
            0x0E => self.multiply(s, t, true, |s, t| unsigned(s) * signed(t), clamp_low),
            0x0F => self.multiply(
                s,
                t,
                true,
                |s, t| (signed(s) * signed(t)) << 16,
                clamp_signed,
            ),
            0x10 => self.add(s, t, |s, t, carry| s + t + carry),
            0x11 => self.add(s, t, |s, t, carry| s - t - carry),
            0x13 => self.absolute(s, t),
            0x14 => self.add_carry(s, t),
            0x15 => self.subtract_carry(s, t),
            0x1D => self.read_accumulator(element),
            0x20..=0x23 => self.compare(s, t, i.funct()),
            0x24 => self.clip_low(s, t),
            0x25 => self.clip_high(s, t),
            0x26 => self.clip_ones(s, t),
            0x27 => self.merge(s, t),
            0x28 => self.bitwise(s, t, |s, t| s & t),
            0x29 => self.bitwise(s, t, |s, t| !(s & t)),
            0x2A => self.bitwise(s, t, |s, t| s | t),
            0x2B => self.bitwise(s, t, |s, t| !(s | t)),
            0x2C => self.bitwise(s, t, |s, t| s ^ t),
            0x2D => self.bitwise(s, t, |s, t| !(s ^ t)),
            0x30..=0x36 => self.single_lane(i, element, vd, t),
            0x37 | 0x3F => return,
            _ => {
                self.set_low(from_fn(|lane| s[lane].wrapping_add(t[lane])));
                [0; 8]
            }
        };
        self.vpr[vd] = Vector(result);
    }

    fn set_low(&mut self, values: Lanes) {
        for (accumulator, value) in self.accumulator.iter_mut().zip(values) {
            *accumulator = (*accumulator & !0xFFFF) | i64::from(value);
        }
    }

    fn multiply(
        &mut self,
        s: Lanes,
        t: Lanes,
        accumulate: bool,
        product: fn(u16, u16) -> i64,
        clamp: fn(i64) -> u16,
    ) -> Lanes {
        from_fn(|lane| {
            let base = if accumulate {
                self.accumulator[lane]
            } else {
                0
            };
            self.accumulator[lane] = wrap(base + product(s[lane], t[lane]));
            clamp(self.accumulator[lane])
        })
    }

    fn round(&mut self, t: Lanes, vs: usize, applies: fn(i64) -> bool) -> Lanes {
        let shift = if vs & 1 != 0 { 16 } else { 0 };
        from_fn(|lane| {
            let accumulator = self.accumulator[lane];
            if applies(accumulator) {
                self.accumulator[lane] = wrap(accumulator + (signed(t[lane]) << shift));
            }
            clamp_signed(self.accumulator[lane])
        })
    }

    fn multiply_quantized(&mut self, s: Lanes, t: Lanes) -> Lanes {
        from_fn(|lane| {
            let mut product = i32::from(s[lane] as i16) * i32::from(t[lane] as i16);
            if product < 0 {
                product += 31;
            }
            self.accumulator[lane] = i64::from(product) << 16;
            quantize(product)
        })
    }

    fn accumulate_quantized(&mut self) -> Lanes {
        from_fn(|lane| {
            let accumulator = self.accumulator[lane];
            let mut product = (accumulator >> 16) as i32;
            if product & 0x20 == 0 {
                if product < 0 {
                    product += 32;
                } else if product >= 32 {
                    product -= 32;
                }
            }
            self.accumulator[lane] = (i64::from(product) << 16) | (accumulator & 0xFFFF);
            quantize(product)
        })
    }

    fn add(&mut self, s: Lanes, t: Lanes, operation: fn(i64, i64, i64) -> i64) -> Lanes {
        let carries = self.vco;
        let sums: [i64; 8] = from_fn(|lane| {
            operation(
                signed(s[lane]),
                signed(t[lane]),
                i64::from(flag(carries, lane)),
            )
        });
        self.set_low(sums.map(|sum| sum as u16));
        self.vco = 0;
        sums.map(|sum| sum.clamp(-0x8000, 0x7FFF) as u16)
    }

    fn absolute(&mut self, s: Lanes, t: Lanes) -> Lanes {
        let pairs: [(u16, u16); 8] = from_fn(|lane| match (s[lane] as i16).signum() {
            -1 if t[lane] == 0x8000 => (0x8000, 0x7FFF),
            -1 => (t[lane].wrapping_neg(), t[lane].wrapping_neg()),
            0 => (0, 0),
            _ => (t[lane], t[lane]),
        });
        self.set_low(pairs.map(|(accumulator, _)| accumulator));
        pairs.map(|(_, result)| result)
    }

    fn add_carry(&mut self, s: Lanes, t: Lanes) -> Lanes {
        let mut carries = 0;
        let result = from_fn(|lane| {
            let sum = u32::from(s[lane]) + u32::from(t[lane]);
            carries |= u16::from(sum > 0xFFFF) << lane;
            sum as u16
        });
        self.vco = carries;
        self.set_low(result);
        result
    }

    fn subtract_carry(&mut self, s: Lanes, t: Lanes) -> Lanes {
        let mut flags = 0;
        let result = from_fn(|lane| {
            let difference = i32::from(s[lane]) - i32::from(t[lane]);
            flags |= u16::from(difference < 0) << lane | u16::from(difference != 0) << (lane + 8);
            difference as u16
        });
        self.vco = flags;
        self.set_low(result);
        result
    }

    fn read_accumulator(&self, element: u32) -> Lanes {
        match element {
            8 => self
                .accumulator
                .map(|accumulator| (accumulator >> 32) as u16),
            9 => self.accumulator.map(middle),
            10 => self.accumulator.map(low),
            _ => [0; 8],
        }
    }

    fn compare(&mut self, s: Lanes, t: Lanes, funct: u32) -> Lanes {
        let flags = self.vco;
        let mut compare = 0;
        let result = from_fn(|lane| {
            let (a, b) = (s[lane] as i16, t[lane] as i16);
            let carry = flag(flags, lane);
            let not_equal = flag(flags, lane + 8);
            let condition = match funct {
                0x20 => a < b || (a == b && carry && not_equal),
                0x21 => a == b && !not_equal,
                0x22 => a != b || not_equal,
                _ => a > b || (a == b && !(carry && not_equal)),
            };
            compare |= u16::from(condition) << lane;
            if condition { s[lane] } else { t[lane] }
        });
        self.vcc = compare;
        self.vco = 0;
        self.set_low(result);
        result
    }

    fn clip_low(&mut self, s: Lanes, t: Lanes) -> Lanes {
        let (flags, extension) = (self.vco, self.vce);
        let mut compare = self.vcc;
        let result = from_fn(|lane| {
            let (a, b) = (u32::from(s[lane]), u32::from(t[lane]));
            let not_equal = flag(flags, lane + 8);
            if flag(flags, lane) {
                if !not_equal {
                    let sum = a + b;
                    let zero = sum & 0xFFFF == 0;
                    let carry = sum > 0xFFFF;
                    let less = if flag(u16::from(extension), lane) {
                        zero || carry
                    } else {
                        zero && carry
                    };
                    compare = (compare & !(1 << lane)) | u16::from(less) << lane;
                }
                if flag(compare, lane) {
                    t[lane].wrapping_neg()
                } else {
                    s[lane]
                }
            } else {
                if !not_equal {
                    let greater = a >= b;
                    compare = (compare & !(1 << (lane + 8))) | u16::from(greater) << (lane + 8);
                }
                if flag(compare, lane + 8) {
                    t[lane]
                } else {
                    s[lane]
                }
            }
        });
        self.vcc = compare;
        self.vco = 0;
        self.vce = 0;
        self.set_low(result);
        result
    }

    fn clip_high(&mut self, s: Lanes, t: Lanes) -> Lanes {
        let (mut flags, mut compare, mut extension) = (0, 0, 0);
        let result = from_fn(|lane| {
            let (a, b) = (i32::from(s[lane] as i16), i32::from(t[lane] as i16));
            let sign = (a ^ b) < 0;
            let (less, greater, equal, value) = if sign {
                let sum = a + b;
                extension |= u8::from(sum == -1) << lane;
                (
                    sum <= 0,
                    b < 0,
                    sum == 0 || sum == -1,
                    if sum <= 0 { -b } else { a },
                )
            } else {
                let difference = a - b;
                (
                    b < 0,
                    difference >= 0,
                    difference == 0,
                    if difference >= 0 { b } else { a },
                )
            };
            flags |= u16::from(sign) << lane | u16::from(!equal) << (lane + 8);
            compare |= u16::from(less) << lane | u16::from(greater) << (lane + 8);
            value as u16
        });
        self.vco = flags;
        self.vcc = compare;
        self.vce = extension;
        self.set_low(result);
        result
    }

    fn clip_ones(&mut self, s: Lanes, t: Lanes) -> Lanes {
        let mut compare = 0;
        let result = from_fn(|lane| {
            let (a, b) = (i32::from(s[lane] as i16), i32::from(t[lane] as i16));
            let (less, greater, value) = if (a ^ b) < 0 {
                let less = a + b < 0;
                (less, b < 0, if less { !b } else { a })
            } else {
                let greater = a - b >= 0;
                (b < 0, greater, if greater { b } else { a })
            };
            compare |= u16::from(less) << lane | u16::from(greater) << (lane + 8);
            value as u16
        });
        self.vco = 0;
        self.vcc = compare;
        self.vce = 0;
        self.set_low(result);
        result
    }

    fn merge(&mut self, s: Lanes, t: Lanes) -> Lanes {
        let compare = self.vcc;
        let result = from_fn(|lane| {
            if flag(compare, lane) {
                s[lane]
            } else {
                t[lane]
            }
        });
        self.vco = 0;
        self.set_low(result);
        result
    }

    fn bitwise(&mut self, s: Lanes, t: Lanes, operation: fn(u16, u16) -> u16) -> Lanes {
        let result = from_fn(|lane| operation(s[lane], t[lane]));
        self.set_low(result);
        result
    }

    fn single_lane(&mut self, i: Instruction, element: u32, vd: usize, t: Lanes) -> Lanes {
        let source = self.vpr[i.rt()].0[(element & 7) as usize];
        let lane = i.rd() & 7;
        let mut result = self.vpr[vd].0;
        result[lane] = match i.funct() {
            0x33 => t[lane],
            0x32 | 0x36 => {
                self.div_in = Some(source);
                self.div_out
            }
            funct => {
                let input = match (funct & 1 != 0, self.div_in.take()) {
                    (true, Some(high)) => (i32::from(high) << 16) | i32::from(source),
                    _ => i32::from(source as i16),
                };
                let output = reciprocal(input, funct >= 0x34);
                self.div_out = (output >> 16) as u16;
                output as u16
            }
        };
        self.set_low(t);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(funct: u32, vd: u32, vs: u32, vt: u32, element: u32) -> Instruction {
        Instruction(0x4A00_0000 | element << 21 | vt << 16 | vs << 11 | vd << 6 | funct)
    }

    fn lanes(values: &[u16]) -> Lanes {
        let mut lanes = [0; 8];
        lanes[..values.len()].copy_from_slice(values);
        lanes
    }

    fn unit(s: &[u16], t: &[u16]) -> Rsp {
        let mut rsp = Rsp::default();
        rsp.vpr[1] = Vector(lanes(s));
        rsp.vpr[2] = Vector(lanes(t));
        rsp
    }

    fn run(rsp: &mut Rsp, funct: u32) -> Lanes {
        rsp.compute(op(funct, 3, 1, 2, 0));
        rsp.vpr[3].0
    }

    fn low_accumulator(rsp: &Rsp) -> Lanes {
        rsp.accumulator.map(low)
    }

    #[test]
    fn builds_the_estimate_tables() {
        assert_eq!(reciprocals(), RECIPROCALS);
        assert_eq!(inverse_square_roots(), INVERSE_SQUARE_ROOTS);
        assert_eq!((RECIPROCALS[0], RECIPROCALS[511]), (0xFFFF, 0x0040));
        assert_eq!(
            (INVERSE_SQUARE_ROOTS[0], INVERSE_SQUARE_ROOTS[1]),
            (0x6A09, 0xFFFF)
        );
    }

    #[test]
    fn broadcasts_the_selected_elements() {
        let mut rsp = unit(&[], &[0, 1, 2, 3, 4, 5, 6, 7]);
        for (element, expected) in [
            (0, [0, 1, 2, 3, 4, 5, 6, 7]),
            (2, [0, 0, 2, 2, 4, 4, 6, 6]),
            (3, [1, 1, 3, 3, 5, 5, 7, 7]),
            (5, [1, 1, 1, 1, 5, 5, 5, 5]),
            (12, [4; 8]),
        ] {
            rsp.compute(op(0x2A, 3, 1, 2, element));

            assert_eq!(rsp.vpr[3].0, expected, "e{element}");
        }
    }

    #[test]
    fn applies_bitwise_operations() {
        for (funct, expected) in [
            (0x28, 0xF000),
            (0x29, 0x0FFF),
            (0x2A, 0xFFF0),
            (0x2B, 0x000F),
            (0x2C, 0x0FF0),
            (0x2D, 0xF00F),
        ] {
            let mut rsp = unit(&[0xF0F0; 8], &[0xFF00; 8]);

            assert_eq!(run(&mut rsp, funct), [expected; 8]);
            assert_eq!(low_accumulator(&rsp), [expected; 8]);
        }
    }

    #[test]
    fn multiplies_and_accumulates_with_clamping() {
        let large = 0x1_0000_0000;
        for (funct, s, t, accumulator, expected) in [
            (
                0x00,
                vec![0x4000, 0x8000],
                vec![0x4000, 0x8000],
                vec![],
                vec![0x2000, 0x7FFF],
            ),
            (
                0x01,
                vec![0x4000, 0x8000, 0x8000],
                vec![0x4000, 0x8000, 0x4000],
                vec![],
                vec![0x2000, 0xFFFF, 0],
            ),
            (0x04, vec![0xFFFF], vec![0xFFFF], vec![], vec![0xFFFE]),
            (0x05, vec![0xFFFF], vec![0xFFFF], vec![], vec![0xFFFF]),
            (0x06, vec![0xFFFF], vec![0xFFFF], vec![], vec![0x0001]),
            (
                0x07,
                vec![0x8000, 2],
                vec![0x7FFF, 3],
                vec![],
                vec![0x8000, 6],
            ),
            (
                0x08,
                vec![1, 1],
                vec![1, 1],
                vec![0x1_0000, 0x7FFF_FFFF_FFFF],
                vec![1, 0x8000],
            ),
            (0x09, vec![0x100], vec![0x100], vec![], vec![2]),
            (
                0x0C,
                vec![0, 0, 0xFFFF],
                vec![0, 0, 0xFFFF],
                vec![large, -large],
                vec![0xFFFF, 0, 0xFFFE],
            ),
            (0x0D, vec![0xFFFF], vec![2], vec![], vec![0xFFFF]),
            (0x0E, vec![0xFFFF], vec![0xFFFF], vec![], vec![0x0001]),
            (0x0F, vec![2], vec![3], vec![], vec![6]),
        ] {
            let mut rsp = unit(&s, &t);
            for (lane, value) in accumulator.into_iter().enumerate() {
                rsp.accumulator[lane] = value;
            }

            assert_eq!(run(&mut rsp, funct), lanes(&expected), "funct {funct:#x}");
        }
    }

    #[test]
    fn wraps_the_accumulator_at_48_bits() {
        let mut rsp = unit(&[1], &[1]);
        rsp.accumulator[0] = 0x7FFF_FFFF_FFFF;

        run(&mut rsp, 0x08);

        assert_eq!(rsp.accumulator[0], -0x7FFF_FFFF_FFFF);
    }

    #[test]
    fn rounds_the_accumulator_by_sign() {
        let mut rsp = unit(&[], &[1, 1]);
        rsp.accumulator[1] = -0x1_0000;

        assert_eq!(run(&mut rsp, 0x02), lanes(&[1, 0xFFFF]));

        let mut rsp = rsp_with_accumulator(&[0, -0x1_0000]);
        rsp.compute(op(0x0A, 3, 4, 2, 0));

        assert_eq!(rsp.vpr[3].0, lanes(&[0, 0xFFFF]));
    }

    fn rsp_with_accumulator(accumulator: &[i64]) -> Rsp {
        let mut rsp = unit(&[], &[1, 1]);
        rsp.accumulator[..accumulator.len()].copy_from_slice(accumulator);
        rsp
    }

    #[test]
    fn quantizes_mpeg_products() {
        let mut rsp = unit(&[0x100, 0xFFFF], &[0x100, 1]);

        assert_eq!(run(&mut rsp, 0x03), lanes(&[0x7FF0, 0]));
        assert_eq!(rsp.accumulator[1], 30 << 16);

        let mut rsp = rsp_with_accumulator(&[0x20 << 16 | 0x1234, -64 << 16, 64 << 16, 1 << 16]);

        assert_eq!(run(&mut rsp, 0x0B), lanes(&[0x10, 0xFFF0, 0x10, 0]));
        assert_eq!(rsp.accumulator[0], 0x20 << 16 | 0x1234);
        assert_eq!(rsp.accumulator[1], -32 << 16);
    }

    #[test]
    fn adds_and_subtracts_with_carry_in_and_saturation() {
        let mut rsp = unit(&[1, 0x7FFF, 0x8000], &[2, 1, 0x8000]);
        rsp.vco = 1;

        assert_eq!(run(&mut rsp, 0x10), lanes(&[4, 0x7FFF, 0x8000]));
        assert_eq!(low_accumulator(&rsp)[1..3], [0x8000, 0]);
        assert_eq!(rsp.vco, 0);

        let mut rsp = unit(&[5, 0x8000], &[2, 1]);
        rsp.vco = 1;

        assert_eq!(run(&mut rsp, 0x11), lanes(&[2, 0x8000]));
        assert_eq!(low_accumulator(&rsp)[1], 0x7FFF);
    }

    #[test]
    fn takes_the_sign_of_the_source() {
        let mut rsp = unit(&[0x8000, 0xFFFF, 0, 3], &[0x8000, 5, 9, 5]);

        assert_eq!(run(&mut rsp, 0x13), lanes(&[0x7FFF, 0xFFFB, 0, 5]));
        assert_eq!(low_accumulator(&rsp)[0], 0x8000);
    }

    #[test]
    fn produces_carry_and_borrow_flags() {
        let mut rsp = unit(&[0xFFFF, 1], &[2, 2]);

        assert_eq!(run(&mut rsp, 0x14), lanes(&[1, 3]));
        assert_eq!(rsp.vco, 1);

        let mut rsp = unit(&[1, 3, 5], &[2, 3, 3]);

        assert_eq!(run(&mut rsp, 0x15), lanes(&[0xFFFF, 0, 2]));
        assert_eq!(rsp.vco, 0x0501);
    }

    #[test]
    fn reads_each_accumulator_slice() {
        for (element, expected) in [(8, 0x1234), (9, 0x5678), (10, 0x9ABC), (0, 0)] {
            let mut rsp = rsp_with_accumulator(&[0x1234_5678_9ABC]);
            rsp.compute(op(0x1D, 3, 1, 2, element));

            assert_eq!(rsp.vpr[3].0[0], expected);
        }
    }

    #[test]
    fn selects_on_comparisons() {
        for (funct, expected, compare) in [
            (0x20, [1, 1], 0x05),
            (0x21, [2, 1], 0xE8),
            (0x22, [1, 2], 0x17),
            (0x23, [2, 2], 0xFA),
        ] {
            let mut rsp = unit(&[1, 2, 3, 3, 3], &[2, 1, 3, 3, 3]);
            rsp.vco = 0x1404;

            assert_eq!(
                run(&mut rsp, funct),
                lanes(&[expected[0], expected[1], 3, 3, 3])
            );
            assert_eq!((rsp.vcc, rsp.vco), (compare, 0), "funct {funct:#x}");
        }
    }

    #[test]
    fn merges_on_the_compare_flags() {
        let mut rsp = unit(&[1, 2], &[3, 4]);
        rsp.vcc = 1;
        rsp.vco = 0xFFFF;

        assert_eq!(run(&mut rsp, 0x27), lanes(&[1, 4]));
        assert_eq!(rsp.vco, 0);
    }

    #[test]
    fn clips_against_high_limits() {
        let mut rsp = unit(
            &[5, 0xFFFB, 0xFFFC, 5, 3, 0xFFFE],
            &[0xFFFD, 3, 3, 3, 5, 0xFFFE],
        );

        assert_eq!(run(&mut rsp, 0x25), [5, 0xFFFD, 0xFFFD, 3, 3, 0xFFFE, 0, 0]);
        assert_eq!((rsp.vco, rsp.vcc, rsp.vce), (0x1B07, 0xE926, 4));
    }

    #[test]
    fn clips_with_ones_complement() {
        let mut rsp = unit(&[5, 0xFFFB, 5, 3, 0xFFFE], &[0xFFFD, 3, 3, 5, 0xFFFD]);
        rsp.vco = 0xFFFF;
        rsp.vce = 0xFF;

        assert_eq!(run(&mut rsp, 0x26), lanes(&[5, 0xFFFC, 3, 3, 0xFFFD]));
        assert_eq!((rsp.vco, rsp.vcc, rsp.vce), (0, 0xF512, 0));
    }

    #[test]
    fn clips_against_low_limits_from_previous_flags() {
        let mut rsp = unit(&[7, 1, 1, 9, 3, 7], &[5, 0xFFFF, 1, 4, 7, 3]);
        rsp.vco = 0x0907;
        rsp.vcc = 0x0805;
        rsp.vce = 4;

        assert_eq!(run(&mut rsp, 0x24), lanes(&[0xFFFB, 1, 1, 4, 3, 3]));
        assert_eq!((rsp.vco, rsp.vcc, rsp.vce), (0, 0xE803, 0));
    }

    #[test]
    fn moves_a_single_element() {
        let mut rsp = unit(&[], &[10, 11, 12, 13, 14, 15, 16, 17]);
        rsp.vpr[3] = Vector([9; 8]);

        rsp.compute(op(0x33, 3, 5, 2, 0));

        assert_eq!(rsp.vpr[3].0, [9, 9, 9, 9, 9, 15, 9, 9]);
        assert_eq!(low_accumulator(&rsp), [10, 11, 12, 13, 14, 15, 16, 17]);
    }

    #[test]
    fn computes_reciprocals_and_inverse_square_roots() {
        let mut rsp = unit(&[], &[1, 1, 0, 2, 0x8000, 0xFFFF, 0, 0]);
        for (funct, lane, element) in [
            (0x30, 4, 8),
            (0x32, 6, 9),
            (0x31, 7, 10),
            (0x31, 0, 10),
            (0x34, 1, 11),
            (0x35, 2, 12),
            (0x36, 3, 13),
            (0x31, 5, 14),
        ] {
            rsp.compute(op(funct, 3, lane, 2, element));
        }

        assert_eq!(
            rsp.vpr[3].0,
            [0xFFFF, 0x4000, 0, 0xFFFF, 0xC000, 0x7FDF, 0x7FFF, 0x7FFF]
        );
        assert_eq!((rsp.div_out, rsp.div_in), (0xFFFF, None));
    }

    #[test]
    fn zeroes_the_destination_on_reserved_opcodes() {
        let mut rsp = unit(&[1], &[2]);
        rsp.vpr[3] = Vector([9; 8]);

        assert_eq!(run(&mut rsp, 0x12), [0; 8]);
        assert_eq!(low_accumulator(&rsp)[0], 3);
    }

    #[test]
    fn leaves_the_destination_on_no_operation() {
        let mut rsp = unit(&[1], &[2]);
        rsp.vpr[3] = Vector([9; 8]);

        assert_eq!(run(&mut rsp, 0x37), [9; 8]);
    }
}
