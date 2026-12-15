use super::{
    Clip, Combine, Image, Modes, Rdp, Rgba, Setup, Tile, framebuffer::Memory, tile, tmem::Load,
};
use crate::rdram::Cells;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DrawState {
    modes: Modes,
    clip: Clip,
    color_image: Image,
    depth_image: u32,
    fill_color: u32,
    combine: Combine,
    primitive: Rgba,
    environment: Rgba,
    key_center: Rgba,
    key_scale: Rgba,
    k4: i32,
    k5: i32,
    primitive_lod_fraction: i32,
    blend_color: Rgba,
    fog_color: Rgba,
    key_width: [i32; 3],
    primitive_depth: i32,
    primitive_slope: i32,
    tiles: [Tile; 8],
    convert: [i32; 4],
    min_level: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Draw {
        state: usize,
        setup: Setup,
    },
    Load {
        index: usize,
        tile: Tile,
        image: tile::Image,
        kind: Load,
        word: u64,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Batch {
    pub states: Vec<DrawState>,
    pub ops: Vec<Op>,
}

impl Batch {
    pub(crate) fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub(crate) fn draws(&self) -> usize {
        self.ops
            .iter()
            .filter(|op| matches!(op, Op::Draw { .. }))
            .count()
    }

    fn draw(&mut self, state: DrawState, setup: Setup) {
        if self.states.last() != Some(&state) {
            self.states.push(state);
        }
        let state = self.states.len() - 1;
        self.ops.push(Op::Draw { state, setup });
    }
}

impl Rdp {
    pub(crate) fn defer(&mut self) {
        self.batch.get_or_insert_default();
    }

    pub(crate) fn take_batch(&mut self) -> Batch {
        self.batch.as_mut().map(std::mem::take).unwrap_or_default()
    }

    pub(crate) fn execute(&mut self, batch: &Batch, rdram: &Cells) {
        for op in &batch.ops {
            match *op {
                Op::Draw { state, setup } => {
                    self.apply(&batch.states[state]);
                    self.draw(&setup, rdram);
                }
                Op::Load {
                    index,
                    tile,
                    image,
                    kind,
                    word,
                } => {
                    self.tiles[index] = tile;
                    self.load(rdram, &image, index, kind, word);
                }
            }
        }
    }

    pub(super) fn submit(&mut self, setup: &Setup, rdram: &Cells) {
        match self.batch.take() {
            Some(mut batch) => {
                batch.draw(self.draw_state(), *setup);
                self.batch = Some(batch);
            }
            None => self.draw(setup, rdram),
        }
    }

    pub(super) fn submit_load(&mut self, rdram: &Cells, index: usize, kind: Load, word: u64) {
        let (tile, image) = (self.tiles[index], self.texture_image);
        match &mut self.batch {
            Some(batch) => batch.ops.push(Op::Load {
                index,
                tile,
                image,
                kind,
                word,
            }),
            None => self.load(rdram, &image, index, kind, word),
        }
    }

    fn load(&mut self, rdram: &Cells, image: &tile::Image, index: usize, kind: Load, word: u64) {
        let mut hidden = std::mem::take(&mut self.hidden);
        let memory = Memory::new(rdram, &mut hidden);
        self.tmem
            .load(&memory, image, &self.tiles[index], kind, word);
        self.hidden = hidden;
    }

    fn draw_state(&self) -> DrawState {
        DrawState {
            modes: self.modes,
            clip: self.clip,
            color_image: self.color_image,
            depth_image: self.depth_image,
            fill_color: self.fill_color,
            combine: self.combine,
            primitive: self.inputs.primitive,
            environment: self.inputs.environment,
            key_center: self.inputs.key_center,
            key_scale: self.inputs.key_scale,
            k4: self.inputs.k4,
            k5: self.inputs.k5,
            primitive_lod_fraction: self.inputs.primitive_lod_fraction,
            blend_color: self.blend_color,
            fog_color: self.fog_color,
            key_width: self.key_width,
            primitive_depth: self.primitive_depth,
            primitive_slope: self.primitive_slope,
            tiles: self.tiles,
            convert: self.convert,
            min_level: self.min_level,
        }
    }

    fn apply(&mut self, state: &DrawState) {
        self.modes = state.modes;
        self.clip = state.clip;
        self.color_image = state.color_image;
        self.depth_image = state.depth_image;
        self.fill_color = state.fill_color;
        self.combine = state.combine;
        self.inputs.primitive = state.primitive;
        self.inputs.environment = state.environment;
        self.inputs.key_center = state.key_center;
        self.inputs.key_scale = state.key_scale;
        self.inputs.k4 = state.k4;
        self.inputs.k5 = state.k5;
        self.inputs.primitive_lod_fraction = state.primitive_lod_fraction;
        self.blend_color = state.blend_color;
        self.fog_color = state.fog_color;
        self.key_width = state.key_width;
        self.primitive_depth = state.primitive_depth;
        self.primitive_slope = state.primitive_slope;
        self.tiles = state.tiles;
        self.convert = state.convert;
        self.min_level = state.min_level;
    }
}

#[cfg(test)]
mod tests;
