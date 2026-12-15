use std::ops::Range;

use super::{
    COPY, Footprint,
    deferred::{Batch, DrawState, Op, STATE_WORDS},
    edge::{self, ATTRIBUTES, Primitive},
    tile::{self, Tile},
    tmem::Load,
};

pub const DRAW_WORDS: usize = 36;
pub const SPAN_WORDS: usize = 24;
pub const PASS_WORDS: usize = 8;
pub const BIN_SIZE: u32 = 8;
pub const LOAD_WORDS: usize = 12;
pub const SEGMENT_WORDS: usize = 4;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GpuBatch {
    pub states: Vec<u32>,
    pub draws: Vec<u32>,
    pub spans: Vec<u32>,
    pub passes: Vec<u32>,
    pub loads: Vec<u32>,
    pub segments: Vec<u32>,
    pub bins: Vec<u32>,
}

#[derive(Default)]
struct Encoder {
    gpu: GpuBatch,
    target: Option<(super::Image, u32)>,
    pass: Option<[u32; PASS_WORDS]>,
    segment: [u32; SEGMENT_WORDS],
    written: Vec<Range<usize>>,
    draws: u32,
    loads: u32,
    sequential: bool,
    bounds: Vec<(u32, [u32; 4])>,
}

impl Encoder {
    fn close_pass(&mut self) {
        let bounds = std::mem::take(&mut self.bounds);
        if let Some(mut pass) = self.pass.take() {
            pass[7] = bin(&mut self.gpu.bins, &pass, &bounds);
            self.gpu.passes.extend(pass);
        }
    }

    fn close_segment(&mut self) {
        self.close_pass();
        let passes = (self.gpu.passes.len() / PASS_WORDS) as u32;
        self.segment[3] = passes - self.segment[2];
        if self.segment[1] + self.segment[3] > 0 {
            self.gpu.segments.extend(self.segment);
        }
        self.segment = [self.loads, 0, passes, 0];
        self.target = None;
        self.written.clear();
    }

    fn load(&mut self, tile: &Tile, image: &tile::Image, kind: Load, word: u64) {
        let reads = Footprint::load_range(*image, kind, word);
        let overlaps = reads.is_some_and(|reads| {
            self.written
                .iter()
                .any(|written| written.start < reads.end && reads.start < written.end)
        });
        if overlaps {
            self.close_segment();
        }
        let kind = match kind {
            Load::Tile => 0,
            Load::Block => 1,
            Load::Tlut => 2,
        };
        self.gpu.loads.extend([
            kind,
            image.size,
            image.width,
            image.address,
            tile.format,
            tile.size,
            tile.line,
            tile.address,
            tile.s.low as u32,
            tile.t.low as u32,
            word as u32,
            (word >> 32) as u32,
        ]);
        debug_assert_eq!(self.gpu.loads.len() % LOAD_WORDS, 0);
        self.segment[1] += 1;
        self.loads += 1;
    }

    fn draw(&mut self, state: usize, draw_state: &DrawState, primitive: &Primitive) {
        let images = (draw_state.color_image(), draw_state.depth_image());
        let sequential = draw_state.sequential();
        if self.target != Some(images) || sequential || self.sequential {
            self.close_pass();
            self.target = Some(images);
        }
        self.sequential = sequential;
        let copy = draw_state.cycle_type() == COPY;
        let bounds = encode_draw(&mut self.gpu, state, self.loads, copy, primitive);
        let current = self.pass.get_or_insert([
            self.draws,
            0,
            u32::MAX,
            u32::MAX,
            0,
            0,
            u32::from(sequential),
            0,
        ]);
        current[1] += 1;
        if let Some(area @ [left, top, right, bottom]) = bounds {
            self.bounds.push((self.draws, area));
            current[2] = current[2].min(left);
            current[3] = current[3].min(top);
            current[4] = current[4].max(right);
            current[5] = current[5].max(bottom);
        }
        self.written
            .extend(draw_state.writes().into_iter().flatten());
        self.draws += 1;
    }
}

impl Batch {
    pub(crate) fn encode(&self) -> GpuBatch {
        let mut encoder = Encoder::default();
        for state in &self.states {
            let words = state.words();
            debug_assert_eq!(words.len(), STATE_WORDS);
            encoder.gpu.states.extend(words);
        }
        for op in &self.ops {
            match op {
                Op::Draw { state, setup } => {
                    let draw_state = &self.states[*state];
                    let copy = draw_state.cycle_type() == COPY;
                    let primitive = edge::walk(setup, draw_state.clip(), copy);
                    encoder.draw(*state, draw_state, &primitive);
                }
                Op::Load {
                    tile,
                    image,
                    kind,
                    word,
                    ..
                } => encoder.load(tile, image, *kind, *word),
            }
        }
        encoder.close_segment();
        encoder.gpu
    }
}

fn bin(bins: &mut Vec<u32>, pass: &[u32; PASS_WORDS], bounds: &[(u32, [u32; 4])]) -> u32 {
    let [left, top, right, bottom] = [pass[2], pass[3], pass[4], pass[5]];
    if left > right || top > bottom {
        return 0;
    }
    let columns = (right - left) / BIN_SIZE + 1;
    let rows = (bottom - top) / BIN_SIZE + 1;
    let mut lists = vec![Vec::new(); (columns * rows) as usize];
    for &(draw, [first_x, first_y, last_x, last_y]) in bounds {
        for row in (first_y - top) / BIN_SIZE..=(last_y - top) / BIN_SIZE {
            for column in (first_x - left) / BIN_SIZE..=(last_x - left) / BIN_SIZE {
                lists[(row * columns + column) as usize].push(draw);
            }
        }
    }
    let base = bins.len() as u32;
    let mut offset = base + lists.len() as u32 + 1;
    for list in &lists {
        bins.push(offset);
        offset += list.len() as u32;
    }
    bins.push(offset);
    bins.extend(lists.into_iter().flatten());
    base
}

fn encode_draw(
    gpu: &mut GpuBatch,
    state: usize,
    slot: u32,
    copy: bool,
    primitive: &Primitive,
) -> Option<[u32; 4]> {
    let rows = (primitive.last - primitive.first + 1).max(0);
    let offset = (gpu.spans.len() / SPAN_WORDS) as u32;
    let mut draw = vec![
        state as u32,
        u32::from(primitive.flip),
        primitive.first as u32,
        rows as u32,
        offset,
        primitive.tile as u32,
        primitive.levels,
        primitive.depth_slope as u32,
    ];
    draw.extend(primitive.step.map(|value| value as u32));
    draw.extend(primitive.correct_x.map(|value| value as u32));
    draw.extend(primitive.correct_y.map(|value| value as u32));
    draw.extend(primitive.texture_dy.map(|value| value as u32));
    draw.push(slot);
    debug_assert_eq!(draw.len(), DRAW_WORDS);
    gpu.draws.extend(draw);
    let before = i32::from(copy);
    let mut bounds: Option<[u32; 4]> = None;
    for y in primitive.first..primitive.first + rows {
        let span = primitive
            .spans
            .iter()
            .find(|span| span.y == y && span.valid);
        let mut words = [0; SPAN_WORDS];
        if let Some(span) = span {
            let invalid = span
                .invalid
                .iter()
                .enumerate()
                .fold(0, |bits, (index, &flag)| bits | (u32::from(flag) << index));
            words[0] = 1;
            words[1] = span.left as u32;
            words[2] = span.right as u32;
            words[3] = span.unclipped as u32;
            words[4..8].copy_from_slice(&span.major.map(|value| value as u32));
            words[8..12].copy_from_slice(&span.minor.map(|value| value as u32));
            words[12] = invalid;
            words[13..13 + ATTRIBUTES].copy_from_slice(&span.values.map(|value| value as u32));
            let (low, high) = (
                span.left.min(span.right) - before,
                span.left.max(span.right),
            );
            let area = [
                low.max(0) as u32,
                y.max(0) as u32,
                high.max(0) as u32,
                y.max(0) as u32,
            ];
            bounds = Some(bounds.map_or(area, |[left, top, right, bottom]| {
                [
                    left.min(area[0]),
                    top.min(area[1]),
                    right.max(area[2]),
                    bottom.max(area[3]),
                ]
            }));
        }
        gpu.spans.extend(words);
    }
    bounds
}

#[cfg(test)]
mod tests;
