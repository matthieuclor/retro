mod blender;
mod combiner;
mod copy;
mod coverage;
mod deferred;
mod depth;
mod edge;
mod footprint;
mod framebuffer;
mod gpu;
mod lod;
mod render;
mod texture;
mod tile;
mod tmem;

use blender::Shift;
use combiner::{Combine, Inputs, Rgba};
pub(crate) use deferred::Batch;
use edge::{Clip, Setup};
pub(crate) use footprint::{Effects, Footprint};
use framebuffer::{Image, Read};
use tile::Tile;
use tmem::{Load, Tmem};

use crate::rdram::Cells;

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
const MAX_WORDS: usize = 22;
const LATCH_WORDS: usize = 18;
const STATE_COMMANDS: [u64; 15] = [
    0x2A, 0x2B, 0x2C, 0x2D, 0x2E, 0x2F, 0x37, 0x38, 0x39, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x3F,
];
const SET_TILE: u64 = 0x35;
const SET_TILE_SIZE: u64 = 0x32;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Modes(u64);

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
    shift: Shift,
    past_shift: Shift,
    past_slope: i32,
}

impl Latches {
    fn words(&self) -> [u32; LATCH_WORDS] {
        let values = [
            self.pixel[0],
            self.pixel[1],
            self.pixel[2],
            self.pixel[3],
            self.blended[0],
            self.blended[1],
            self.blended[2],
            self.memory.color[0],
            self.memory.color[1],
            self.memory.color[2],
            self.memory.alpha,
            self.memory.coverage as i32,
            self.shade_alpha,
            self.shift.first,
            self.shift.second,
            self.past_shift.first,
            self.past_shift.second,
            self.past_slope,
        ];
        values.map(|value| value as u32)
    }

    fn from_words(words: [u32; LATCH_WORDS]) -> Self {
        let value = |index: usize| words[index] as i32;
        Self {
            pixel: [value(0), value(1), value(2), value(3)],
            blended: [value(4), value(5), value(6)],
            memory: Read {
                color: [value(7), value(8), value(9)],
                alpha: value(10),
                coverage: words[11],
            },
            shade_alpha: value(12),
            shift: Shift {
                first: value(13),
                second: value(14),
            },
            past_shift: Shift {
                first: value(15),
                second: value(16),
            },
            past_slope: value(17),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rdp {
    pending: [u64; MAX_WORDS],
    count: usize,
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
    masks: Vec<u8>,
    texture_image: tile::Image,
    tiles: [Tile; 8],
    tmem: Tmem,
    convert: [i32; 4],
    min_level: i32,
    last: Vec<u64>,
    tile_words: [[u64; 2]; 8],
    batch: Option<Batch>,
    frame: u32,
    position: (i32, i32),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct State {
    pub words: Vec<u64>,
    pub tmem: Vec<u8>,
    pub latches: Vec<u32>,
    pub frame: u32,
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
    pub(crate) fn with_hidden(hidden: Vec<u8>) -> Self {
        Self {
            hidden,
            ..Self::default()
        }
    }

    pub(crate) fn hidden(&self) -> &[u8] {
        &self.hidden
    }

    pub(crate) fn hidden_bits(&self, halves: usize) -> Vec<u8> {
        if self.hidden.len() == halves {
            self.hidden.clone()
        } else {
            vec![framebuffer::CLEAN; halves]
        }
    }

    pub(crate) fn state(&self) -> State {
        let registers = STATE_COMMANDS
            .iter()
            .map(|&command| self.last.get(command as usize).copied().unwrap_or(0))
            .chain(self.tile_words.iter().flatten().copied())
            .filter(|&word| word != 0);
        State {
            words: registers
                .chain(self.pending[..self.count].iter().copied())
                .collect(),
            tmem: self.tmem.bytes(),
            latches: self.latches.words().to_vec(),
            frame: self.frame,
        }
    }

    pub(crate) fn restore(hidden: Vec<u8>, state: &State, rdram: &Cells) -> Self {
        let mut rdp = Self::with_hidden(hidden);
        for &word in &state.words {
            rdp.push(word, rdram);
        }
        rdp.tmem.restore(&state.tmem);
        rdp.frame = state.frame;
        if let Ok(words) = state.latches.as_slice().try_into() {
            rdp.latches = Latches::from_words(words);
        }
        rdp
    }

    pub fn push(&mut self, word: u64, rdram: &Cells) -> bool {
        self.pending[self.count] = word;
        self.count += 1;
        let command = (self.pending[0] >> 56) & 0x3F;
        if self.count < length(command) {
            return false;
        }
        self.remember(command, word);
        let pending = self.pending;
        let words = &pending[..std::mem::take(&mut self.count)];
        let field = |shift: u32, mask: u64| ((word >> shift) & mask) as i32;
        match command {
            0x08..=0x0F => self.submit(&Setup::triangle(words), rdram),
            0x24 | 0x25 | 0x36 => {
                let inclusive = matches!(self.modes.cycle_type(), COPY | FILL);
                let setup = if command == 0x36 {
                    Setup::rectangle(words[0], inclusive)
                } else {
                    Setup::texture_rectangle(words, inclusive, command == 0x25)
                };
                self.submit(&setup, rdram);
            }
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
            0x29 => self.frame = self.frame.wrapping_add(1),
            0x2F => self.modes = Modes(word),
            0x30 | 0x33 | 0x34 => {
                let index = ((word >> 24) & 7) as usize;
                let kind = match command {
                    0x30 => Load::Tlut,
                    0x33 => Load::Block,
                    _ => Load::Tile,
                };
                self.tiles[index].resize(word);
                self.submit_load(rdram, index, kind, word);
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
            0x3F => self.color_image = Image::decode(word),
            _ => {}
        }
        true
    }

    fn remember(&mut self, command: u64, word: u64) {
        match command {
            SET_TILE => self.tile_words[((word >> 24) & 7) as usize][0] = word,
            0x30 | SET_TILE_SIZE | 0x33 | 0x34 => {
                let size = (word & !(0x3F << 56)) | (SET_TILE_SIZE << 56);
                self.tile_words[((word >> 24) & 7) as usize][1] = size;
            }
            _ => {
                if self.last.is_empty() {
                    self.last.resize(64, 0);
                }
                self.last[command as usize] = word;
            }
        }
    }

    fn draw(&mut self, setup: &Setup, rdram: &Cells) {
        let primitive = edge::walk(setup, &self.clip, self.modes.cycle_type() == COPY);
        self.render(&primitive, rdram);
    }
}

#[cfg(test)]
mod tests;
