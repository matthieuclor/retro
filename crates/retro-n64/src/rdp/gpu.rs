use super::{
    COPY, FILL,
    deferred::{Batch, DrawState, Op, STATE_WORDS},
    edge::{self, ATTRIBUTES, Primitive},
};

pub const DRAW_WORDS: usize = 36;
pub const SPAN_WORDS: usize = 24;
pub const PASS_WORDS: usize = 6;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GpuBatch {
    pub states: Vec<u32>,
    pub draws: Vec<u32>,
    pub spans: Vec<u32>,
    pub passes: Vec<u32>,
}

pub(crate) fn supported(state: &DrawState, op: &Op) -> bool {
    matches!(op, Op::Draw { .. }) && state.cycle_type() == FILL
}

impl Batch {
    pub(crate) fn retain_supported(&mut self) {
        let states = &self.states;
        self.ops.retain(|op| match op {
            Op::Draw { state, .. } => supported(&states[*state], op),
            Op::Load { .. } => false,
        });
    }

    pub(crate) fn encode(&self) -> GpuBatch {
        let mut gpu = GpuBatch::default();
        for state in &self.states {
            let words = state.words();
            debug_assert_eq!(words.len(), STATE_WORDS);
            gpu.states.extend(words);
        }
        let mut target = None;
        let mut pass: Option<[u32; PASS_WORDS]> = None;
        let mut index = 0;
        for op in &self.ops {
            let Op::Draw { state, setup } = op else {
                continue;
            };
            let draw_state = &self.states[*state];
            let primitive = edge::walk(setup, draw_state.clip(), draw_state.cycle_type() == COPY);
            let images = (draw_state.color_image(), draw_state.depth_image());
            if target != Some(images) {
                gpu.passes.extend(pass.take().into_iter().flatten());
                target = Some(images);
            }
            let bounds = encode_draw(&mut gpu, *state, &primitive);
            let current = pass.get_or_insert([index, 0, u32::MAX, u32::MAX, 0, 0]);
            current[1] += 1;
            if let Some([left, top, right, bottom]) = bounds {
                current[2] = current[2].min(left);
                current[3] = current[3].min(top);
                current[4] = current[4].max(right);
                current[5] = current[5].max(bottom);
            }
            index += 1;
        }
        gpu.passes.extend(pass.into_iter().flatten());
        gpu
    }
}

fn encode_draw(gpu: &mut GpuBatch, state: usize, primitive: &Primitive) -> Option<[u32; 4]> {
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
    draw.push(0);
    debug_assert_eq!(draw.len(), DRAW_WORDS);
    gpu.draws.extend(draw);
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
            let (low, high) = (span.left.min(span.right), span.left.max(span.right));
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
