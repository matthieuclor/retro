pub const MAX: u32 = 0x3FFFF;

const OPAQUE: u32 = 0;
const INTERPENETRATING: u32 = 1;
const TRANSPARENT: u32 = 2;

const EXPONENTS: [(u32, u32); 8] = [
    (6, 0x00000),
    (5, 0x20000),
    (4, 0x30000),
    (3, 0x38000),
    (2, 0x3C000),
    (1, 0x3E000),
    (0, 0x3F000),
    (0, 0x3F800),
];

pub fn compress(z: u32) -> u16 {
    let z = z & MAX;
    let leading = (!z << 14).leading_zeros().min(7);
    let (shift, _) = EXPONENTS[leading as usize];
    let mantissa = if shift >= 2 {
        (z >> (shift - 2)) & 0x1FFC
    } else {
        (z << (2 - shift)) & 0x1FFC
    };
    ((leading << 13) | mantissa) as u16
}

pub fn decompress(stored: u16) -> u32 {
    let value = u32::from(stored) >> 2;
    let (shift, add) = EXPONENTS[((value >> 11) & 7) as usize];
    (((value & 0x7FF) << shift) + add) & MAX
}

pub fn encode_slope(value: u32) -> u32 {
    [(0xFF00, 8), (0xF0F0, 4), (0xCCCC, 2), (0xAAAA, 1)]
        .iter()
        .filter(|(mask, _)| value & mask != 0)
        .map(|(_, bit)| bit)
        .sum()
}

fn highest(value: u32) -> u32 {
    if value == 0 {
        0
    } else {
        1 << (31 - value.leading_zeros())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Test {
    pub z: u32,
    pub slope: u32,
    pub stored: u16,
    pub hidden: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub pass: bool,
    pub farther: bool,
    pub coverage: Option<u32>,
}

pub fn compare(test: Test, mode: u32, overflow: bool, coverage: u32) -> Outcome {
    let old = decompress(test.stored);
    let precision = u32::from(test.stored >> 13);
    let mut memory_slope = 1 << ((u32::from(test.stored & 3) << 2) | u32::from(test.hidden));
    let mut coplanar = false;
    if precision < 3 {
        if memory_slope == 0x8000 {
            coplanar = true;
            memory_slope = 0xFFFF;
        } else {
            memory_slope = (memory_slope << 1).max(16 >> precision);
        }
    }
    let unshifted = highest(test.slope | memory_slope);
    let slope = unshifted << 3;
    let z = test.z;
    let farther = coplanar || z + slope >= old;
    let nearer = coplanar || z as i32 - slope as i32 <= old as i32;
    let front = z < old;
    let max = old == MAX;
    let outcome = |pass: bool| Outcome {
        pass,
        farther,
        coverage: None,
    };
    match mode {
        OPAQUE => outcome(max || if overflow { front } else { nearer }),
        INTERPENETRATING if front && farther && overflow => {
            let shift = encode_slope(unshifted & 0xFFFF);
            let factor = ((old >> shift).wrapping_sub(z >> shift)) & 0xF;
            Outcome {
                pass: true,
                farther,
                coverage: Some(((factor * coverage) >> 3) & 0xF),
            }
        }
        INTERPENETRATING => outcome(max || if overflow { front } else { nearer }),
        TRANSPARENT => outcome(front || max),
        _ => outcome(farther && nearer && !max),
    }
}

#[cfg(test)]
mod tests;
