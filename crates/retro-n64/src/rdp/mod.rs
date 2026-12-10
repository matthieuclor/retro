mod blender;
mod combiner;
mod copy;
mod coverage;
mod depth;
mod edge;
mod framebuffer;
mod lod;
mod render;
mod texture;
mod tile;
mod tmem;

use blender::Shift;
use combiner::{Combine, Inputs, Rgba};
use edge::{Clip, Setup};
use framebuffer::{Image, Read};
use tile::Tile;
use tmem::{Load, Tmem};

const ADDRESS_MASK: u32 = 0x00FF_FFFF;
const ONE_CYCLE: u64 = 0;
const TWO_CYCLE: u64 = 1;
const COPY: u64 = 2;
const FILL: u64 = 3;

const KEY: u32 = 40;
const FORCE_BLEND: u32 = 14;
const ALPHA_COVERAGE: u32 = 13;
const COVERAGE_TIMES_ALPHA: u32 = 12;
const COLOR_ON_COVERAGE: u32 = 7;
const IMAGE_READ: u32 = 6;
const DEPTH_UPDATE: u32 = 5;
const DEPTH_COMPARE: u32 = 4;
const ANTIALIAS: u32 = 3;
const PRIMITIVE_DEPTH: u32 = 2;
const RANDOM_ALPHA: u32 = 1;
const ALPHA_COMPARE: u32 = 0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Modes(u64);

impl Modes {
    fn cycle_type(self) -> u64 {
        (self.0 >> 52) & 3
    }

    fn flag(self, bit: u32) -> bool {
        (self.0 >> bit) & 1 != 0
    }

    fn field(self, shift: u32, mask: u64) -> u32 {
        ((self.0 >> shift) & mask) as u32
    }

    fn blender(self, cycle: usize, input: u32) -> u32 {
        self.field(30 - 4 * input - 2 * cycle as u32, 3)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Latches {
    pixel: Rgba,
    blended: [i32; 3],
    memory: Read,
    shade_alpha: i32,
    seed: u32,
    shift: Shift,
    past_shift: Shift,
    past_slope: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rdp {
    pending: Vec<u64>,
    modes: Modes,
    clip: Clip,
    color_image: Image,
    depth_image: u32,
    fill_color: u32,
    combine: Combine,
    inputs: Inputs,
    blend_color: Rgba,
    fog_color: Rgba,
    key_width: [i32; 3],
    primitive_depth: i32,
    primitive_slope: i32,
    latches: Latches,
    hidden: Vec<u8>,
    written: Vec<framebuffer::Span>,
    texture_image: tile::Image,
    tiles: [Tile; 8],
    tmem: Tmem,
    convert: [i32; 4],
    min_level: i32,
}

fn length(command: u64) -> usize {
    match command {
        0x08..=0x0F => {
            let shade = if command & 4 != 0 { 8 } else { 0 };
            let texture = if command & 2 != 0 { 8 } else { 0 };
            let depth = if command & 1 != 0 { 2 } else { 0 };
            4 + shade + texture + depth
        }
        0x24 | 0x25 => 2,
        _ => 1,
    }
}

fn signed9(value: i32) -> i32 {
    (value << 23) >> 23
}

fn unpack(word: u64) -> Rgba {
    [24, 16, 8, 0].map(|shift| ((word >> shift) & 0xFF) as i32)
}

impl Rdp {
    pub fn take_written(&mut self) -> Vec<framebuffer::Span> {
        std::mem::take(&mut self.written)
    }

    pub fn push(&mut self, word: u64, rdram: &mut [u8]) -> bool {
        self.pending.push(word);
        let command = (self.pending[0] >> 56) & 0x3F;
        if self.pending.len() < length(command) {
            return false;
        }
        let words = std::mem::take(&mut self.pending);
        let field = |shift: u32, mask: u64| ((word >> shift) & mask) as i32;
        match command {
            0x08..=0x0F => self.draw(&Setup::triangle(&words), rdram),
            0x24 | 0x25 | 0x36 => {
                let inclusive = matches!(self.modes.cycle_type(), COPY | FILL);
                let setup = if command == 0x36 {
                    Setup::rectangle(words[0], inclusive)
                } else {
                    Setup::texture_rectangle(&words, inclusive, command == 0x25)
                };
                self.draw(&setup, rdram);
            }
            0x29 => return true,
            0x2A => {
                self.key_width[1] = field(44, 0xFFF);
                self.key_width[2] = field(32, 0xFFF);
                self.inputs.key_center[1] = field(24, 0xFF);
                self.inputs.key_scale[1] = field(16, 0xFF);
                self.inputs.key_center[2] = field(8, 0xFF);
                self.inputs.key_scale[2] = field(0, 0xFF);
            }
            0x2B => {
                self.key_width[0] = field(16, 0xFFF);
                self.inputs.key_center[0] = field(8, 0xFF);
                self.inputs.key_scale[0] = field(0, 0xFF);
            }
            0x2C => {
                self.convert =
                    [45, 36, 27, 18].map(|shift| (signed9(field(shift, 0x1FF)) << 1) + 1);
                self.inputs.k4 = field(9, 0x1FF);
                self.inputs.k5 = field(0, 0x1FF);
            }
            0x2D => self.clip = Clip::decode(word),
            0x2E => {
                self.primitive_depth = field(0, 0x7FFF_0000);
                self.primitive_slope = field(0, 0xFFFF);
            }
            0x2F => self.modes = Modes(word),
            0x30 | 0x33 | 0x34 => {
                let index = ((word >> 24) & 7) as usize;
                let kind = match command {
                    0x30 => Load::Tlut,
                    0x33 => Load::Block,
                    _ => Load::Tile,
                };
                self.tiles[index].resize(word);
                let mut hidden = std::mem::take(&mut self.hidden);
                let memory = framebuffer::Memory::new(rdram, &mut hidden);
                self.tmem
                    .load(&memory, &self.texture_image, &self.tiles[index], kind, word);
                self.hidden = hidden;
            }
            0x32 => self.tiles[((word >> 24) & 7) as usize].resize(word),
            0x35 => self.tiles[((word >> 24) & 7) as usize].set(word),
            0x37 => self.fill_color = word as u32,
            0x38 => self.fog_color = unpack(word),
            0x39 => self.blend_color = unpack(word),
            0x3A => {
                self.inputs.primitive = unpack(word);
                self.inputs.primitive_lod_fraction = field(32, 0xFF);
                self.min_level = field(40, 0x1F);
            }
            0x3B => self.inputs.environment = unpack(word),
            0x3C => self.combine = Combine::decode(word),
            0x3D => self.texture_image = tile::Image::decode(word),
            0x3E => self.depth_image = word as u32 & ADDRESS_MASK,
            0x3F => {
                self.color_image = Image {
                    address: word as u32 & ADDRESS_MASK,
                    width: field(32, 0x3FF) as u32 + 1,
                    size: field(51, 3) as u32,
                    format: field(53, 7) as u32,
                };
            }
            _ => {}
        }
        false
    }

    fn draw(&mut self, setup: &Setup, rdram: &mut [u8]) {
        let primitive = edge::walk(setup, &self.clip, self.modes.cycle_type() == COPY);
        self.render(&primitive, rdram);
    }
}

#[cfg(test)]
mod tests;
