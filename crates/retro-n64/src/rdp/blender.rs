pub const MEMORY: u32 = 1;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Shift {
    pub first: i32,
    pub second: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Factors {
    pub first: i32,
    pub second: i32,
    pub memory: bool,
}

pub fn divide(numerator: i32, sum: i32) -> i32 {
    let divisor = sum & 0xF;
    let inverse = !divisor & 0xF;
    let numerator = numerator & 0x7FF;
    let mut result = 0;
    let mut partial = (inverse + (numerator >> 8) + 1) & 7;
    for bit in 0..8 {
        let next = (numerator >> (7 - bit)) & 1;
        let total = if result & (0x100 >> bit) != 0 {
            inverse + (partial << 1) + next + 1
        } else {
            divisor + (partial << 1) + next
        };
        partial = total & 7;
        if total & 0x10 != 0 {
            result |= 1 << (7 - bit);
        }
    }
    result
}

pub fn blend(
    first: [i32; 3],
    second: [i32; 3],
    factors: Factors,
    shift: Shift,
    divided: bool,
) -> [i32; 3] {
    let mut a = factors.first >> 3;
    let mut b = factors.second >> 3;
    if factors.memory {
        a = (a >> shift.first) & 0x3C;
        b = (b >> shift.second) | 3;
    }
    let sum = ((a & !3) + (b & !3) + 4) >> 2;
    let mut output = [0; 3];
    for (channel, value) in output.iter_mut().enumerate() {
        let total = first[channel] * a + second[channel] * (b + 1);
        *value = if divided {
            divide(total >> 2, sum)
        } else {
            (total >> 5) & 0xFF
        };
    }
    output
}

#[cfg(test)]
mod tests;
