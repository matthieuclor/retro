use std::ops::Range;

use super::{
    ADDRESS_MASK, COPY, DEPTH_COMPARE, DEPTH_UPDATE, FILL, Modes, ONE_CYCLE, TWO_CYCLE, edge::Clip,
    framebuffer::Image, length, tile, tmem::Load,
};

const SLACK: usize = 16;
const SPACE: usize = ADDRESS_MASK as usize + 1;
const LOAD_TLUT: u64 = 0x30;
const LOAD_BLOCK: u64 = 0x33;
const LOAD_TILE: u64 = 0x34;
const EDGE_WORDS: usize = 3;
const SETUP_CLOCKS: u64 = 16;
const ROW_CLOCKS: u64 = 1;
const SYNC_LOAD_CLOCKS: u64 = 25;
const SYNC_PIPE_CLOCKS: u64 = 50;
const SYNC_TILE_CLOCKS: u64 = 33;
const BUS_BITS: u64 = 64;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Effects {
    pub reads: Option<Range<usize>>,
    pub writes: [Option<Range<usize>>; 2],
    pub sync: bool,
    pub clocks: u64,
}

impl Effects {
    pub(crate) fn ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.reads
            .iter()
            .chain(self.writes.iter().flatten())
            .cloned()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Footprint {
    header: u64,
    edges: [u64; EDGE_WORDS],
    index: usize,
    remaining: usize,
    clip: Clip,
    modes: Modes,
    color_image: Image,
    depth_image: u32,
    texture_image: tile::Image,
}

impl Footprint {
    pub(crate) fn draw_ranges(
        modes: Modes,
        clip: Clip,
        color_image: Image,
        depth_image: u32,
    ) -> [Option<Range<usize>>; 2] {
        Self {
            modes,
            clip,
            color_image,
            depth_image,
            ..Self::default()
        }
        .draw()
    }

    pub(crate) fn load_range(
        texture_image: tile::Image,
        kind: Load,
        word: u64,
    ) -> Option<Range<usize>> {
        let command = match kind {
            Load::Tile => LOAD_TILE,
            Load::Block => LOAD_BLOCK,
            Load::Tlut => LOAD_TLUT,
        };
        Self {
            texture_image,
            ..Self::default()
        }
        .load(command, word)
    }

    pub fn push(&mut self, word: u64) -> Option<Effects> {
        if self.remaining == 0 {
            self.header = word;
            self.remaining = length((word >> 56) & 0x3F);
            self.index = 0;
        }
        if let Some(edge) = self.edges.get_mut(self.index) {
            *edge = word;
        }
        self.index += 1;
        self.remaining -= 1;
        (self.remaining == 0).then(|| self.apply(word))
    }

    fn apply(&mut self, word: u64) -> Effects {
        let command = (self.header >> 56) & 0x3F;
        let mut effects = Effects::default();
        match command {
            0x08..=0x0F => {
                effects.writes = self.draw();
                effects.clocks = self.primitive(self.triangle());
            }
            0x24 | 0x25 | 0x36 => {
                effects.writes = self.draw();
                effects.clocks = self.primitive(self.rectangle());
            }
            0x26 => effects.clocks = SYNC_LOAD_CLOCKS,
            0x27 => effects.clocks = SYNC_PIPE_CLOCKS,
            0x28 => effects.clocks = SYNC_TILE_CLOCKS,
            0x29 => effects.sync = true,
            0x2D => self.clip = Clip::decode(word),
            0x2F => self.modes = Modes(word),
            0x30 | 0x33 | 0x34 => {
                effects.reads = self.load(command, word);
                effects.clocks = self.load_clocks(command, word);
            }
            0x3D => self.texture_image = tile::Image::decode(word),
            0x3E => self.depth_image = word as u32 & ADDRESS_MASK,
            0x3F => self.color_image = Image::decode(word),
            _ => {}
        }
        effects
    }

    fn primitive(&self, (skipped, rows, pixels): (u64, u64, u64)) -> u64 {
        let pixel_clocks = match self.modes.cycle_type() {
            ONE_CYCLE => pixels,
            TWO_CYCLE => pixels * 2,
            _ => (pixels * (4 << self.color_image.size)).div_ceil(BUS_BITS),
        };
        SETUP_CLOCKS + (skipped + rows) * ROW_CLOCKS + pixel_clocks
    }

    fn skipped(&self, top: i32, bottom: i32) -> u64 {
        (bottom.min(self.clip.top >> 2) - top).max(0) as u64
    }

    fn rows(&self, top: i32, bottom: i32) -> u64 {
        let top = top.max(self.clip.top >> 2);
        let bottom = bottom.min(self.clip.bottom >> 2);
        let rows = (bottom - top).max(0) as u64;
        if self.clip.field { rows / 2 } else { rows }
    }

    fn columns(&self, left: i32, right: i32) -> u64 {
        (right.min(self.clip.right >> 2) - left.max(self.clip.left >> 2)).max(0) as u64
    }

    fn rectangle(&self) -> (u64, u64, u64) {
        let field = |shift: u32| ((self.header >> shift) & 0xFFF) as i32 >> 2;
        let inclusive = i32::from(matches!(self.modes.cycle_type(), COPY | FILL));
        let (top, bottom) = (field(0), field(32) + inclusive);
        let rows = self.rows(top, bottom);
        (
            self.skipped(top, bottom),
            rows,
            rows * self.columns(field(12), field(44) + inclusive),
        )
    }

    fn triangle(&self) -> (u64, u64, u64) {
        let [header, low, major] = self.edges;
        let y = |shift: u32| (((header >> shift) as i32) << 18) >> 18;
        let (bottom, middle, top) = (y(32), y(16), y(0));
        let start = i64::from((major >> 32) as i32);
        let slope = i64::from(major as i32);
        let major_x = start + slope * i64::from(middle - top) / 4;
        let width = (major_x - i64::from((low >> 32) as i32)).unsigned_abs() >> 16;
        let rows = self.rows(top >> 2, bottom >> 2);
        let span = width.min(self.columns(i32::MIN, i32::MAX));
        (self.skipped(top >> 2, bottom >> 2), rows, rows * span / 2)
    }

    fn load_clocks(&self, command: u64, word: u64) -> u64 {
        let field = |word: u64, shift: u32| (word >> shift) & 0xFFF;
        let (sl, tl, sh, th) = (
            field(self.header, 44),
            field(self.header, 32),
            field(word, 12),
            field(word, 0),
        );
        let span = |low: u64, high: u64, shift: u32| {
            if high >= low {
                ((high - low) >> shift) + 1
            } else {
                0
            }
        };
        let bits = 4 << self.texture_image.size;
        let (rows, clocks) = match command {
            LOAD_BLOCK => (1, (span(sl, sh, 0) * bits).div_ceil(BUS_BITS)),
            LOAD_TLUT => (1, span(sl, sh, 2)),
            _ => (
                span(tl, th, 2),
                (span(sl, sh, 2) * span(tl, th, 2) * bits).div_ceil(BUS_BITS),
            ),
        };
        SETUP_CLOCKS + rows * ROW_CLOCKS + clocks
    }

    fn draw(&self) -> [Option<Range<usize>>; 2] {
        let image = &self.color_image;
        let shift = image.size.saturating_sub(1);
        let before = if self.modes.cycle_type() == COPY {
            SLACK
        } else {
            0
        };
        let color = self.region(image.address as usize & !((1 << shift) - 1), shift, before);
        let depth = matches!(self.modes.cycle_type(), ONE_CYCLE | TWO_CYCLE)
            && (self.modes.flag(DEPTH_COMPARE) || self.modes.flag(DEPTH_UPDATE));
        [
            Some(color),
            depth.then(|| self.region(self.depth_image as usize & !1, 1, 0)),
        ]
    }

    fn region(&self, base: usize, shift: u32, before: usize) -> Range<usize> {
        let width = self.color_image.width as usize;
        let top = (self.clip.top >> 2) as usize;
        let bottom = (self.clip.bottom >> 2) as usize;
        let right = (self.clip.right >> 2) as usize + 2;
        bounded(
            (base + ((width * top) << shift)).saturating_sub(before)
                ..base + ((width * bottom + right) << shift) + SLACK,
        )
    }

    fn load(&self, command: u64, word: u64) -> Option<Range<usize>> {
        let image = &self.texture_image;
        if image.size == 0 {
            return None;
        }
        let field = |shift: u32| ((word >> shift) & 0xFFF) as usize;
        let (sl, tl, sh, th) = (field(44), field(32), field(12), field(0));
        let (step, texels) = match (image.size, command == LOAD_TLUT) {
            (1, _) => (8, 8),
            (2, true) => (2, 1),
            (2, false) => (8, 4),
            _ => (8, 2),
        };
        let (first, last, start, end) = if command == LOAD_BLOCK {
            (tl & 0x3FF, tl & 0x3FF, sl, sh)
        } else {
            (tl >> 2, th >> 2, sl >> 2, sh >> 2)
        };
        if last < first {
            return None;
        }
        let length = (end.wrapping_sub(start) + 1) & 0xFFF;
        let reads = length.div_ceil(texels) * step + SLACK;
        let width = image.width as usize;
        let bytes = |texel: usize| (texel << image.size) >> 1;
        let address = image.address as usize;
        Some(bounded(
            address + bytes(width * first + start)..address + bytes(width * last + start) + reads,
        ))
    }
}

fn bounded(range: Range<usize>) -> Range<usize> {
    if range.end > SPACE { 0..SPACE } else { range }
}

#[cfg(test)]
mod tests;
