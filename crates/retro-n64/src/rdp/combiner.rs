pub type Rgba = [i32; 4];

const ONE: i32 = 0x100;
const ALPHA: usize = 3;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stage {
    pub rgb: [u32; 4],
    pub alpha: [u32; 4],
}

impl Stage {
    pub fn uses_lod_fraction(&self) -> bool {
        self.rgb[2] == 13 || self.alpha[2] == 0
    }

    pub fn uses_texel1(&self) -> bool {
        self.rgb.contains(&2) || self.rgb[2] == 9 || self.alpha.contains(&2)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Combine(pub [Stage; 2]);

impl Combine {
    pub fn decode(word: u64) -> Self {
        let field = |shift: u32, mask: u64| ((word >> shift) & mask) as u32;
        Self([
            Stage {
                rgb: [field(52, 15), field(28, 15), field(47, 31), field(15, 7)],
                alpha: [field(44, 7), field(12, 7), field(41, 7), field(9, 7)],
            },
            Stage {
                rgb: [field(37, 15), field(24, 15), field(32, 31), field(6, 7)],
                alpha: [field(21, 7), field(3, 7), field(18, 7), field(0, 7)],
            },
        ])
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Inputs {
    pub combined: Rgba,
    pub texel0: Rgba,
    pub texel1: Rgba,
    pub primitive: Rgba,
    pub shade: Rgba,
    pub environment: Rgba,
    pub noise: i32,
    pub key_center: Rgba,
    pub key_scale: Rgba,
    pub k4: i32,
    pub k5: i32,
    pub lod_fraction: i32,
    pub primitive_lod_fraction: i32,
}

impl Inputs {
    fn common(&self, code: u32, channel: usize) -> Option<i32> {
        let color = match code {
            0 => self.combined,
            1 => self.texel0,
            2 => self.texel1,
            3 => self.primitive,
            4 => self.shade,
            5 => self.environment,
            _ => return None,
        };
        Some(color[channel])
    }

    pub fn rgb_a(&self, code: u32, channel: usize) -> i32 {
        self.common(code, channel).unwrap_or(match code {
            6 => ONE,
            7 => self.noise,
            _ => 0,
        })
    }

    fn rgb_b(&self, code: u32, channel: usize) -> i32 {
        self.common(code, channel).unwrap_or(match code {
            6 => self.key_center[channel],
            7 => self.k4,
            _ => 0,
        })
    }

    fn rgb_c(&self, code: u32, channel: usize) -> i32 {
        self.common(code, channel).unwrap_or(match code {
            6 => self.key_scale[channel],
            7..=12 => self.common(code - 7, ALPHA).unwrap_or(0),
            13 => self.lod_fraction,
            14 => self.primitive_lod_fraction,
            15 => self.k5,
            _ => 0,
        })
    }

    fn rgb_d(&self, code: u32, channel: usize) -> i32 {
        self.common(code, channel)
            .unwrap_or(if code == 6 { ONE } else { 0 })
    }

    fn alpha(&self, code: u32) -> i32 {
        self.rgb_d(code, ALPHA)
    }

    fn alpha_c(&self, code: u32) -> i32 {
        match code {
            0 => self.lod_fraction,
            6 => self.primitive_lod_fraction,
            _ => self.common(code, ALPHA).unwrap_or(0),
        }
    }
}

pub fn extend(value: i32) -> i32 {
    let value = value & 0x1FF;
    if value & 0x180 == 0x180 {
        value | !0x1FF
    } else {
        value
    }
}

pub fn clamp(value: i32) -> i32 {
    match (value >> 7) & 3 {
        0 | 1 => value & 0xFF,
        2 => 0xFF,
        _ => 0,
    }
}

fn equation(a: i32, b: i32, c: i32, d: i32) -> i32 {
    let c = ((c & 0x1FF) << 23) >> 23;
    (extend(a) - extend(b)) * c + (extend(d) << 8) + 0x80
}

pub fn evaluate(stage: &Stage, inputs: &Inputs) -> Rgba {
    let [a, b, c, d] = stage.rgb;
    let rgb = |channel: usize| {
        equation(
            inputs.rgb_a(a, channel),
            inputs.rgb_b(b, channel),
            inputs.rgb_c(c, channel),
            inputs.rgb_d(d, channel),
        ) & 0x1FFFF
    };
    let [a, b, c, d] = stage.alpha;
    let alpha = equation(
        inputs.alpha(a),
        inputs.alpha(b),
        inputs.alpha_c(c),
        inputs.alpha(d),
    ) >> 8;
    [rgb(0), rgb(1), rgb(2), alpha & 0x1FF]
}

pub fn key_alpha(color: Rgba, width: [i32; 3]) -> i32 {
    let key = |channel: usize| {
        let mut value = (color[channel] << 15) >> 15;
        if value > 0 {
            value = if value & 0xF == 8 {
                0x10 - value
            } else {
                -value
            };
        }
        (width[channel] << 4) + value
    };
    key(0).min(key(1)).min(key(2)).clamp(0, 0xFF)
}

#[cfg(test)]
mod tests;
