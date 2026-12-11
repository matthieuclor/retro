use super::edge::Span;

pub const WIDTH: usize = 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Coverage {
    pub count: u32,
    pub center: bool,
    pub offset_x: i32,
    pub offset_y: i32,
}

fn right_edge(x: i32, mask: u8) -> u8 {
    (0xF0 >> (((x & 7) + 1) >> 1)) as u8 & mask
}

fn left_edge(x: i32, mask: u8) -> u8 {
    (0x0F >> (((x & 7) + 1) >> 1)) as u8 & mask
}

#[cfg(test)]
pub fn masks(span: &Span, flip: bool) -> [u8; WIDTH] {
    let mut masks = [0; WIDTH];
    fill(span, flip, &mut masks);
    masks
}

pub fn fill(span: &Span, flip: bool, masks: &mut [u8]) {
    let (start, end) = if flip {
        (span.right, span.left)
    } else {
        (span.left, span.right)
    };
    if end < start {
        masks[span.right as usize] = 0;
        return;
    }
    let (start, end) = (start as usize, end as usize);
    masks[start..=end].fill(0xFF);
    for line in 0..4 {
        let mask = 0x0A_u8 >> (line & 1);
        let shift = if line < 2 { 4 } else { 0 };
        let shifted = mask << shift;
        if span.invalid[line] {
            masks[start..=end]
                .iter_mut()
                .for_each(|cell| *cell &= !shifted);
            continue;
        }
        let (minor, major) = (span.minor[line], span.major[line]);
        let (minor_pixel, major_pixel) = ((minor >> 3) as usize, (major >> 3) as usize);
        let (first, second, inner, outer) = if flip {
            (
                major_pixel,
                minor_pixel,
                left_edge(major, mask),
                right_edge(minor, mask),
            )
        } else {
            (
                minor_pixel,
                major_pixel,
                left_edge(minor, mask),
                right_edge(major, mask),
            )
        };
        let clear = |cell: &mut u8| *cell &= !shifted;
        masks.iter_mut().take(first + 1).skip(start).for_each(clear);
        masks.iter_mut().take(end + 1).skip(second).for_each(clear);
        if second > first {
            masks[first] |= inner << shift;
            masks[second] |= outer << shift;
        } else if second == first {
            masks[first] |= (inner & outer) << shift;
        }
    }
}

pub fn decode(mask: u8) -> Coverage {
    let mask = u32::from(mask);
    let expanded = (mask & 0x05) | ((mask & 0x5A) << 4) | ((mask & 0xA0) << 8);
    let rows = (0..4).fold(0, |rows, row| {
        rows | (u32::from(expanded & (0xF000 >> (row * 4)) != 0) << row)
    });
    let offset_y = if rows == 0 { 0 } else { rows.trailing_zeros() };
    let columns = (expanded & (0xF000 >> (offset_y * 4))) >> ((offset_y ^ 3) * 4);
    let offset_x = if columns == 0 {
        0
    } else {
        columns.leading_zeros() - 28
    };
    Coverage {
        count: mask.count_ones(),
        center: mask & 0x80 != 0,
        offset_x: offset_x as i32,
        offset_y: offset_y as i32,
    }
}

#[cfg(test)]
mod tests;
