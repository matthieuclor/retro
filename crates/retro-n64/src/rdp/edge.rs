pub const SHADE: usize = 4;
pub const DEPTH: usize = 4;
pub const TEXTURE: usize = 5;
pub const ATTRIBUTES: usize = 8;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Attribute {
    pub value: i32,
    pub dx: i32,
    pub de: i32,
    pub dy: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Clip {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub field: bool,
    pub keep_odd: bool,
}

impl Clip {
    pub fn decode(word: u64) -> Self {
        let field = |shift: u32| ((word >> shift) & 0xFFF) as i32;
        Self {
            left: field(44),
            top: field(32),
            right: field(12),
            bottom: field(0),
            field: word & (1 << 25) != 0,
            keep_odd: word & (1 << 24) != 0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Setup {
    pub flip: bool,
    pub low: i32,
    pub middle: i32,
    pub high: i32,
    pub low_x: i32,
    pub major_x: i32,
    pub middle_x: i32,
    pub low_slope: i32,
    pub major_slope: i32,
    pub middle_slope: i32,
    pub tile: usize,
    pub levels: u32,
    pub attributes: [Attribute; ATTRIBUTES],
}

fn sign_extend(value: i32, bits: u32) -> i32 {
    (value << (32 - bits)) >> (32 - bits)
}

fn signed16(value: i32) -> i32 {
    i32::from(value as i16)
}

fn half(word: u64, index: usize) -> i32 {
    ((word >> (48 - 16 * index)) & 0xFFFF) as i32
}

impl Setup {
    pub fn triangle(words: &[u64]) -> Self {
        let header = words[0];
        let y = |shift: u32| sign_extend((header >> shift) as i32, 14);
        let edge = |word: u64| ((word >> 32) as i32, word as i32);
        let (low_x, low_slope) = edge(words[1]);
        let (major_x, major_slope) = edge(words[2]);
        let (middle_x, middle_slope) = edge(words[3]);
        let mut attributes = [Attribute::default(); ATTRIBUTES];
        let command = header >> 56;
        let mut next = 4;
        for (flag, range) in [(4, 0..SHADE), (2, TEXTURE..ATTRIBUTES)] {
            if command & flag == 0 {
                continue;
            }
            let block = &words[next..next + 8];
            for (index, attribute) in attributes[range].iter_mut().enumerate() {
                let join = |integer: u64, fraction: u64| {
                    (half(integer, index) << 16) | half(fraction, index)
                };
                *attribute = Attribute {
                    value: join(block[0], block[2]),
                    dx: join(block[1], block[3]),
                    de: join(block[4], block[6]),
                    dy: join(block[5], block[7]),
                };
            }
            next += 8;
        }
        if command & 1 != 0 {
            let (value, dx) = edge(words[next]);
            let (de, dy) = edge(words[next + 1]);
            attributes[DEPTH] = Attribute { value, dx, de, dy };
        }
        Self {
            flip: header & (1 << 55) != 0,
            low: y(32),
            middle: y(16),
            high: y(0),
            low_x,
            major_x,
            middle_x,
            low_slope,
            major_slope,
            middle_slope,
            tile: ((header >> 48) & 7) as usize,
            levels: ((header >> 51) & 7) as u32,
            attributes,
        }
    }

    pub fn texture_rectangle(words: &[u64], inclusive: bool, flipped: bool) -> Self {
        let mut setup = Self::rectangle(words[0], inclusive);
        setup.tile = ((words[0] >> 24) & 7) as usize;
        let field = |shift: u32| ((words[1] >> shift) & 0xFFFF) as i32;
        let (s_step, t_step) = (signed16(field(16)) << 11, signed16(field(0)) << 11);
        let (along_x, along_y) = if flipped {
            ([0, t_step], [s_step, 0])
        } else {
            ([s_step, 0], [0, t_step])
        };
        for (index, value) in [field(48), field(32)].into_iter().enumerate() {
            setup.attributes[TEXTURE + index] = Attribute {
                value: value << 16,
                dx: along_x[index],
                de: along_y[index],
                dy: along_y[index],
            };
        }
        setup
    }

    pub fn rectangle(word: u64, inclusive: bool) -> Self {
        let field = |shift: u32| ((word >> shift) & 0xFFF) as i32;
        let low = if inclusive { field(32) | 3 } else { field(32) };
        let x = |value: i32| ((value >> 2) << 16) | ((value & 3) << 14);
        let (right, left) = (x(field(44)), x(field(12)));
        Self {
            flip: true,
            low,
            middle: low,
            high: field(0),
            low_x: right,
            major_x: left,
            middle_x: right,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Span {
    pub y: i32,
    pub valid: bool,
    pub left: i32,
    pub right: i32,
    pub unclipped: i32,
    pub major: [i32; 4],
    pub minor: [i32; 4],
    pub invalid: [bool; 4],
    pub values: [i32; ATTRIBUTES],
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Edges {
    pub start: i32,
    pub middle: i32,
    pub close: i32,
    pub far: i32,
    pub high_limit: i32,
    pub low_limit: i32,
    pub anchor: usize,
    pub right: i32,
    pub right_step: i32,
    pub left: i32,
    pub left_step: i32,
    pub low_left: i32,
    pub low_step: i32,
    pub values: [i32; ATTRIBUTES],
    pub de: [i32; ATTRIBUTES],
    pub difference: [i32; ATTRIBUTES],
    pub step_x: [i32; ATTRIBUTES],
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Primitive {
    pub flip: bool,
    pub tile: usize,
    pub levels: u32,
    pub first: i32,
    pub last: i32,
    pub spans: Vec<Span>,
    pub step: [i32; ATTRIBUTES],
    pub correct_x: [i32; ATTRIBUTES],
    pub correct_y: [i32; ATTRIBUTES],
    pub texture_dy: [i32; 3],
    pub depth_slope: i32,
    pub edges: Edges,
}

fn clip_x(x: i32, low: i32, high: i32) -> (i32, bool, bool) {
    let sticky = i32::from((x >> 1) & 0x1FFF != 0);
    let coarse = ((x >> 13) & 0x1FFE) | sticky;
    let under = x & 0x0800_0000 != 0 || (coarse < low && x & 0x0400_0000 == 0);
    let mut clipped = if under {
        low
    } else {
        ((x >> 13) & 0x3FFE) | sticky
    };
    let over = clipped & 0x2000 != 0 || (clipped & 0x1FFF) >= high;
    if over {
        clipped = high;
    }
    (clipped & 0x1FFF, under, over)
}

fn crossing(x: i32) -> i32 {
    (x ^ (1 << 27)) & (0x3FFF << 14)
}

fn depth_slope(dzdx: i32, dzdy: i32) -> i32 {
    let magnitude = |value: i32| {
        let value = (value >> 16) & 0xFFFF;
        if value & 0x8000 != 0 {
            !value & 0x7FFF
        } else {
            value
        }
    };
    match (magnitude(dzdx) + magnitude(dzdy)) & 0xFFFF {
        sum if sum & 0xC000 != 0 => 0x8000,
        0 => 1,
        1 => 3,
        sum => 2 << (31 - sum.leading_zeros()),
    }
}

pub fn walk(setup: &Setup, clip: &Clip, copy: bool) -> Primitive {
    let flip = setup.flip;
    let major_negative = setup.major_slope < 0;
    let attributes = setup.attributes;
    let mut primitive = Primitive {
        flip,
        tile: setup.tile,
        levels: setup.levels,
        texture_dy: [0, 1, 2].map(|index| attributes[TEXTURE + index].dy & !0x7FFF),
        depth_slope: depth_slope(attributes[DEPTH].dx, attributes[DEPTH].dy),
        ..Primitive::default()
    };
    let offset = major_negative == flip;
    let mut edges = Edges {
        anchor: if offset { 3 } else { 0 },
        values: attributes.map(|attribute| attribute.value),
        de: attributes.map(|attribute| attribute.de),
        ..Edges::default()
    };
    for (index, attribute) in attributes.iter().enumerate() {
        let (shift, bits) = if index == DEPTH { (10, 22) } else { (14, 13) };
        let step = if index == DEPTH {
            attribute.dx
        } else {
            attribute.dx & !0x1F
        };
        primitive.step[index] = step;
        primitive.correct_x[index] = sign_extend(step >> shift, bits);
        primitive.correct_y[index] = sign_extend(attribute.dy >> shift, bits);
        if !copy {
            edges.step_x[index] = (attribute.dx >> 8) & !1;
        }
        if offset {
            let (de, dy) = (attribute.de & !0x1FF, attribute.dy & !0x1FF);
            edges.difference[index] = de
                .wrapping_sub(de >> 2)
                .wrapping_sub(dy)
                .wrapping_add(dy >> 2);
        }
    }
    let (low, middle, high) = (setup.low, setup.middle, setup.high);
    let low_inside = match (low & 0x2000 != 0, low & 0x1000 != 0) {
        (true, _) => true,
        (false, true) => false,
        _ => (low & 0xFFF) < clip.bottom,
    };
    let low_limit = if low_inside { low } else { clip.bottom };
    let high_inside = match (high & 0x2000 != 0, high & 0x1000 != 0) {
        (true, _) => false,
        (false, true) => true,
        _ => high >= clip.top,
    };
    let high_limit = if high_inside { high } else { clip.top };
    let mut far = low_limit | 3;
    if (low >> 2) > (far >> 2) {
        far += 4;
    }
    let close = high_limit & !3;
    primitive.first = high_limit >> 2;
    primitive.last = low_limit >> 2;
    let (clip_low, clip_high) = (clip.left << 1, clip.right << 1);
    let sign = |value: i32| sign_extend(value, 28) & !1;
    let slope = |value: i32| (sign_extend(value, 30) >> 2) & !1;
    edges.start = high & !3;
    edges.middle = middle;
    edges.close = close;
    edges.far = far;
    edges.high_limit = high_limit;
    edges.low_limit = low_limit;
    edges.right = sign(setup.major_x);
    edges.right_step = slope(setup.major_slope);
    edges.left = sign(setup.middle_x);
    edges.left_step = slope(setup.middle_slope);
    edges.low_left = sign(setup.low_x);
    edges.low_step = slope(setup.low_slope);
    primitive.edges = edges;
    let mut right = edges.right;
    let mut left = edges.left;
    let right_step = edges.right_step;
    let mut left_step = edges.left_step;
    let mut values = edges.values;
    let anchor = edges.anchor;
    let (difference, step_x) = (edges.difference, edges.step_x);
    let mut span = Span::default();
    let (mut all_over, mut all_under, mut all_invalid) = (true, true, true);
    for line in edges.start..=far {
        if line == middle {
            left = edges.low_left;
            left_step = edges.low_step;
        }
        let sub = (line & 3) as usize;
        if line >= close {
            if sub == 0 {
                span = Span {
                    y: line >> 2,
                    left: if flip { 0 } else { 0xFFF },
                    right: if flip { 0xFFF } else { 0 },
                    ..Span::default()
                };
                (all_over, all_under, all_invalid) = (true, true, true);
            }
            let (major, major_under, major_over) = clip_x(right, clip_low, clip_high);
            let (minor, minor_under, minor_over) = clip_x(left, clip_low, clip_high);
            all_over &= major_over && minor_over;
            all_under &= major_under && minor_under;
            let crossed = if flip {
                crossing(left) < crossing(right)
            } else {
                crossing(right) < crossing(left)
            };
            let invalid = line < high_limit || line >= low_limit || crossed;
            span.major[sub] = major;
            span.minor[sub] = minor;
            span.invalid[sub] = invalid;
            all_invalid &= invalid;
            if !invalid {
                let (minor, major) = ((minor >> 3) & 0xFFF, (major >> 3) & 0xFFF);
                if flip {
                    span.left = span.left.max(minor);
                    span.right = span.right.min(major);
                } else {
                    span.left = span.left.min(minor);
                    span.right = span.right.max(major);
                }
            }
            if sub == anchor {
                span.unclipped = sign_extend(right >> 16, 12);
                let fraction = (right >> 8) & 0xFF;
                for index in 0..ATTRIBUTES {
                    span.values[index] = ((values[index] & !0x1FF)
                        .wrapping_add(difference[index])
                        .wrapping_sub(fraction.wrapping_mul(step_x[index])))
                        & !0x3FF;
                }
            }
            if sub == 3 {
                let kept = !clip.field || clip.keep_odd == (span.y & 1 != 0);
                span.valid = !all_invalid && !all_over && !all_under && kept;
                primitive.spans.push(span);
            }
        }
        if sub == 3 {
            for (value, attribute) in values.iter_mut().zip(attributes.iter()) {
                *value = value.wrapping_add(attribute.de);
            }
        }
        left = left.wrapping_add(left_step);
        right = right.wrapping_add(right_step);
    }
    primitive
}

#[cfg(test)]
mod tests;
