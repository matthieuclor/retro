use super::{
    Rdp,
    edge::{ATTRIBUTES, TEXTURE},
};

pub const LEVELS: u32 = 48;
const SHARPEN: u32 = 49;
const DETAIL: u32 = 50;

pub type Position = [i32; 3];
pub type Coordinates = (i32, i32);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Level {
    pub tile: u32,
    pub magnify: bool,
    pub distant: bool,
    pub fraction: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Signals {
    pub long: bool,
    pub middle: bool,
    pub short: bool,
    pub end: bool,
    pub before_end: bool,
    pub next: bool,
}

impl Signals {
    pub fn new(length: i32) -> Self {
        Self {
            long: length > 7,
            middle: length == 7,
            short: length == 6,
            ..Self::default()
        }
    }

    pub fn at(&mut self, index: i32, length: i32) {
        self.end = index == length;
        self.before_end = index + 1 == length;
    }

    pub fn shift(&mut self, index: i32, length: i32) {
        self.next = self.end;
        self.end = self.before_end;
        self.before_end = index + 2 == length;
    }
}

pub fn texture(values: &[i32; ATTRIBUTES]) -> Position {
    [values[TEXTURE], values[TEXTURE + 1], values[TEXTURE + 2]]
}

pub fn offset(base: Position, step: Position, factor: i32) -> Position {
    [0, 1, 2].map(|index| base[index].wrapping_add(step[index].wrapping_mul(factor)))
}

fn delta(current: i32, next: i32) -> i32 {
    let extend = |value: i32| (value << 15) >> 15;
    let delta = extend(next) - extend(current);
    if delta & 0x20000 != 0 {
        !delta & 0x1FFFF
    } else {
        delta
    }
}

fn detail(current: Coordinates, next: Coordinates, previous: i32) -> i32 {
    let largest = delta(current.0, next.0)
        .max(delta(current.1, next.1))
        .max(previous);
    let far = if largest & 0x1C000 != 0 { 0x4000 } else { 0 };
    (largest & 0x7FFF) | far
}

fn clamped((s, t): Coordinates) -> bool {
    (s | t) & 0x60000 != 0
}

pub fn lod(current: Coordinates, others: &[Coordinates]) -> Option<i32> {
    if clamped(current) || others.iter().any(|&other| clamped(other)) {
        return None;
    }
    Some(
        others
            .iter()
            .fold(0, |previous, &other| detail(current, other, previous)),
    )
}

pub fn current_positions(
    position: Position,
    step: Position,
    following: Option<Position>,
    signals: &Signals,
) -> (Position, Position) {
    match following {
        Some(start) if signals.end && signals.long => (start, offset(start, step, 1)),
        Some(_) => {
            let back = (signals.before_end && signals.long) || (signals.end && signals.middle);
            let factor = if back { -1 } else { 2 };
            (offset(position, step, 1), offset(position, step, factor))
        }
        None => (offset(position, step, 1), offset(position, step, 2)),
    }
}

pub fn next_positions(
    position: Position,
    step: Position,
    following: Option<Position>,
    signals: &Signals,
) -> (Position, Position) {
    match following {
        Some(start) if signals.next => {
            if signals.long {
                (offset(start, step, 1), offset(start, step, 2))
            } else if signals.middle {
                (start, offset(start, step, 1))
            } else {
                let factor = if signals.short { -1 } else { 2 };
                (offset(position, step, 1), offset(position, step, factor))
            }
        }
        _ => current_positions(position, step, following, signals),
    }
}

impl Rdp {
    pub(super) fn level(&self, lod: Option<i32>, levels: u32) -> Level {
        let sharpen = self.modes.flag(SHARPEN);
        let plain = !sharpen && !self.modes.flag(DETAIL);
        let sharpened = if sharpen { 0x100 } else { 0 };
        match lod {
            Some(lod) if lod & 0x4000 == 0 && lod < 32 => {
                let distant = levels == 0;
                let fraction = if !plain {
                    (lod.max(self.min_level) << 3) | sharpened
                } else if distant {
                    0xFF
                } else {
                    0
                };
                Level {
                    tile: 0,
                    magnify: true,
                    distant,
                    fraction,
                }
            }
            Some(lod) if lod & 0x4000 == 0 => {
                let tile = (((lod >> 5) & 0xFF) as u32).max(1).ilog2();
                let distant = levels == 0 || lod & 0x6000 != 0 || tile >= levels;
                let fraction = if plain && distant {
                    0xFF
                } else {
                    ((lod << 3) >> tile) & 0xFF
                };
                Level {
                    tile,
                    magnify: false,
                    distant,
                    fraction,
                }
            }
            _ => Level {
                tile: 0,
                magnify: false,
                distant: true,
                fraction: 0xFF,
            },
        }
    }

    pub(super) fn levels_enabled(&self) -> bool {
        self.modes.flag(LEVELS)
    }

    fn base_tile(primitive: usize, level: Level, levels: u32) -> usize {
        let index = if level.distant { levels } else { level.tile };
        primitive + index as usize
    }

    pub(super) fn level_tile(&self, primitive: usize, level: Level, levels: u32) -> usize {
        let detail = self.modes.flag(DETAIL) && !level.magnify;
        (Self::base_tile(primitive, level, levels) + usize::from(detail)) & 7
    }

    pub(super) fn level_tiles(
        &self,
        primitive: usize,
        level: Level,
        levels: u32,
    ) -> (usize, usize) {
        let first = self.level_tile(primitive, level, levels);
        let base = Self::base_tile(primitive, level, levels);
        let second = if self.modes.flag(DETAIL) {
            base + if level.distant || level.magnify { 1 } else { 2 }
        } else if level.distant || (!self.modes.flag(SHARPEN) && level.magnify) {
            first
        } else {
            first + 1
        };
        (first, second & 7)
    }
}

#[cfg(test)]
mod tests;
