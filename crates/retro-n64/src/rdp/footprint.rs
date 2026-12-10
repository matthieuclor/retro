use std::ops::Range;

use super::{
    ADDRESS_MASK, COPY, DEPTH_COMPARE, DEPTH_UPDATE, Modes, ONE_CYCLE, TWO_CYCLE, edge::Clip,
    framebuffer::Image, length, tile,
};

const SLACK: usize = 16;
const SPACE: usize = ADDRESS_MASK as usize + 1;
const LOAD_TLUT: u64 = 0x30;
const LOAD_BLOCK: u64 = 0x33;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Effects {
    pub reads: Option<Range<usize>>,
    pub writes: [Option<Range<usize>>; 2],
    pub sync: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Footprint {
    header: u64,
    remaining: usize,
    clip: Clip,
    modes: Modes,
    color_image: Image,
    depth_image: u32,
    texture_image: tile::Image,
}

impl Footprint {
    pub fn push(&mut self, word: u64) -> Option<Effects> {
        if self.remaining == 0 {
            self.header = word;
            self.remaining = length((word >> 56) & 0x3F);
        }
        self.remaining -= 1;
        (self.remaining == 0).then(|| self.apply(word))
    }

    fn apply(&mut self, word: u64) -> Effects {
        let command = (self.header >> 56) & 0x3F;
        let mut effects = Effects::default();
        match command {
            0x08..=0x0F | 0x24 | 0x25 | 0x36 => effects.writes = self.draw(),
            0x29 => effects.sync = true,
            0x2D => self.clip = Clip::decode(word),
            0x2F => self.modes = Modes(word),
            0x30 | 0x33 | 0x34 => effects.reads = self.load(command, word),
            0x3D => self.texture_image = tile::Image::decode(word),
            0x3E => self.depth_image = word as u32 & ADDRESS_MASK,
            0x3F => self.color_image = Image::decode(word),
            _ => {}
        }
        effects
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
