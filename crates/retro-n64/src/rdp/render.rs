use super::{
    ALPHA_COMPARE, ALPHA_COVERAGE, ANTIALIAS, COLOR_ON_COVERAGE, COVERAGE_TIMES_ALPHA,
    DEPTH_COMPARE, DEPTH_UPDATE, FILL, FORCE_BLEND, IMAGE_READ, KEY, Latches, ONE_CYCLE,
    PRIMITIVE_DEPTH, RANDOM_ALPHA, Rdp, TWO_CYCLE,
    blender::{self, Factors, MEMORY, Shift},
    combiner::{self, Rgba},
    coverage::{self, Coverage},
    depth::{self, Test},
    edge::{ATTRIBUTES, DEPTH, Primitive, Span, TEXTURE},
    framebuffer::{self, Memory},
    lod::{self, Coordinates, Position, Signals},
};
use crate::rdram::Cells;

pub(super) const P: u32 = 0;
const A: u32 = 1;
pub(super) const M: u32 = 2;
pub(super) const B: u32 = 3;
const NOISE: u32 = 7;
const NO_DITHER: u32 = 3;

type Values = [i32; ATTRIBUTES];

struct Gradients {
    step: Values,
    correct_x: Values,
    correct_y: Values,
    slope: u32,
    encoded: u32,
}

struct Row {
    y: i32,
    x: i32,
    step: i32,
    length: i32,
    span_length: i32,
    values: Values,
    following: Option<Position>,
}

struct Pass {
    blend: bool,
    wrapped: bool,
}

pub(super) fn noise(x: i32, y: i32, frame: u32, salt: u32) -> i32 {
    let mut value = (x as u32 & 0xFFFF) | ((y as u32) << 16);
    value ^= frame.wrapping_mul(0x9E37_79B9) ^ salt.wrapping_mul(0x85EB_CA6B);
    value ^= value >> 16;
    value = value.wrapping_mul(0x7FEB_352D);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846C_A68B);
    value ^= value >> 16;
    (value & 0x7FFF) as i32
}

fn rgb(color: Rgba) -> [i32; 3] {
    [color[0], color[1], color[2]]
}

fn correct_shade(values: &Values, coverage: Coverage, gradients: &Gradients) -> Rgba {
    let corrected: Rgba = if coverage.count == 8 {
        std::array::from_fn(|channel| values[channel] >> 16)
    } else {
        std::array::from_fn(|channel| {
            let sum = coverage.offset_x * gradients.correct_x[channel]
                + coverage.offset_y * gradients.correct_y[channel];
            (((values[channel] >> 14) << 2) + sum) >> 4
        })
    };
    corrected.map(|value| combiner::clamp(value & 0x1FF))
}

fn correct_depth(value: i32, coverage: Coverage, gradients: &Gradients) -> u32 {
    let z = (value >> 10) & 0x3F_FFFF;
    let corrected = if coverage.count == 8 {
        z >> 3
    } else {
        let sum = coverage.offset_x * gradients.correct_x[DEPTH]
            + coverage.offset_y * gradients.correct_y[DEPTH];
        ((z << 2) + sum) >> 5
    };
    match (corrected & 0x60000) >> 17 {
        0 | 1 => (corrected & 0x3FFFF) as u32,
        2 => depth::MAX,
        _ => 0,
    }
}

fn advance(values: &mut Values, step: &Values, count: i32) {
    for (value, step) in values.iter_mut().zip(step) {
        *value = value.wrapping_add(step.wrapping_mul(count));
    }
}

fn visible(primitive: &Primitive, span: &Span) -> bool {
    span.valid && span.y >= primitive.first && span.y <= primitive.last
}

pub(super) fn rows(primitive: &Primitive) -> impl Iterator<Item = &Span> {
    primitive
        .spans
        .iter()
        .filter(move |span| visible(primitive, span))
}

pub(super) fn texture_step(values: &Values, step: &Values) -> Values {
    let mut next = *values;
    for index in TEXTURE..ATTRIBUTES {
        next[index] = next[index].wrapping_add(step[index]);
    }
    next
}

impl Rdp {
    pub(super) fn render(&mut self, primitive: &Primitive, rdram: &Cells) {
        let mut hidden = std::mem::take(&mut self.hidden);
        let mut memory = Memory::new(rdram, &mut hidden);
        self.restart();
        match self.modes.cycle_type() {
            FILL => self.fill(primitive, &mut memory),
            ONE_CYCLE | TWO_CYCLE => self.shade(primitive, &mut memory),
            _ => self.copy(primitive, &mut memory),
        }
        self.hidden = hidden;
    }

    fn restart(&mut self) {
        self.inputs.combined = [0; 4];
        self.inputs.texel0 = [0; 4];
        self.inputs.texel1 = [0; 4];
        self.inputs.lod_fraction = 0;
        self.inputs.noise = 0;
        self.latches = Latches::default();
    }

    pub(super) fn pixel(&self, y: i32, x: i32) -> u32 {
        (self.color_image.width as i32)
            .wrapping_mul(y)
            .wrapping_add(x) as u32
    }

    fn fill(&self, primitive: &Primitive, memory: &mut Memory) {
        for span in rows(primitive) {
            let (step, length) = if primitive.flip {
                (1, span.left - span.right)
            } else {
                (-1, span.right - span.left)
            };
            let mut x = span.right;
            for _ in 0..=length {
                let pixel = self.pixel(span.y, x);
                self.color_image.fill(memory, pixel, self.fill_color);
                x += step;
            }
        }
    }

    fn shade(&mut self, primitive: &Primitive, memory: &mut Memory) {
        let flip = primitive.flip;
        let mut gradients = Gradients {
            step: primitive.step.map(|step| if flip { step } else { -step }),
            correct_x: primitive.correct_x,
            correct_y: primitive.correct_y,
            slope: primitive.depth_slope as u32,
            encoded: 0,
        };
        let constant = self.modes.flag(PRIMITIVE_DEPTH);
        if constant {
            gradients.step[DEPTH] = 0;
            gradients.correct_x[DEPTH] = 0;
            gradients.correct_y[DEPTH] = 0;
            gradients.slope = self.primitive_slope as u32;
        }
        gradients.encoded = depth::encode_slope(gradients.slope);
        let two = self.modes.cycle_type() == TWO_CYCLE;
        let mut masks = std::mem::take(&mut self.masks);
        masks.resize(coverage::WIDTH, 0);
        for (index, span) in primitive.spans.iter().enumerate() {
            if !visible(primitive, span) {
                continue;
            }
            coverage::fill(span, flip, &mut masks);
            let mut values = span.values;
            if constant {
                values[DEPTH] = self.primitive_depth;
            }
            let (length, skipped) = if flip {
                (span.left - span.right, span.right - span.unclipped)
            } else {
                (span.right - span.left, span.unclipped - span.right)
            };
            let skipped = skipped & 0xFFF;
            advance(&mut values, &gradients.step, skipped);
            let following = primitive
                .spans
                .get(index + 1)
                .filter(|next| visible(primitive, next))
                .map(|next| lod::texture(&next.values));
            let row = Row {
                y: span.y,
                x: span.right,
                step: if flip { 1 } else { -1 },
                length,
                span_length: length + skipped,
                values,
                following,
            };
            if two {
                self.two_cycle(memory, &masks, row, primitive, &gradients);
            } else {
                self.one_cycle(memory, &masks, row, primitive, &gradients);
            }
        }
        self.masks = masks;
    }

    fn one_cycle_level(&self, ahead: Coordinates, far: Position, levels: u32) -> lod::Level {
        self.level(lod::lod(ahead, &[self.divided(far)]), levels)
    }

    fn two_cycle_level(
        &self,
        current: Coordinates,
        position: Position,
        step: Position,
        below: Position,
        levels: u32,
    ) -> lod::Level {
        let next = self.divided(lod::offset(position, step, 1));
        let below = self.divided(lod::offset(position, below, 1));
        self.level(lod::lod(current, &[next, below]), levels)
    }

    fn one_cycle(
        &mut self,
        memory: &mut Memory,
        masks: &[u8],
        row: Row,
        primitive: &Primitive,
        gradients: &Gradients,
    ) {
        let Row {
            y,
            mut x,
            step,
            length,
            span_length,
            mut values,
            following,
        } = row;
        let stage = self.combine.0[1];
        let complete = stage.uses_texel1();
        let enabled = self.levels_enabled();
        let detailed = enabled || stage.uses_lod_fraction();
        let (base, levels) = (primitive.tile, primitive.levels);
        let texture_step = lod::texture(&gradients.step);
        let mut signals = Signals::new(span_length);
        let (mut tile, mut next_tile, mut fraction) = (base, base, 0);
        let mut texel = [0; 4];
        for index in 0..=length {
            let pixel = self.pixel(y, x);
            signals.at(index, length);
            let position = lod::texture(&values);
            let (ahead, far) = lod::current_positions(position, texture_step, following, &signals);
            let ahead = self.divided(ahead);
            let current = self.divided(position);
            if complete && index > 0 {
                self.inputs.lod_fraction = fraction;
            } else if detailed {
                let level = self.one_cycle_level(ahead, far, levels);
                self.inputs.lod_fraction = level.fraction;
                if enabled {
                    tile = self.level_tile(base, level, levels);
                }
            }
            if !complete {
                self.inputs.texel0 = self.texel_at(current, tile, 0, [0; 4]);
            } else {
                if index == 0 {
                    texel = self.texel_at(current, tile, 0, [0; 4]);
                }
                self.inputs.texel0 = texel;
                signals.shift(index, length);
                if detailed {
                    let advanced = lod::offset(position, texture_step, 1);
                    let (next, far) =
                        lod::next_positions(advanced, texture_step, following, &signals);
                    let level = self.one_cycle_level(self.divided(next), far, levels);
                    fraction = level.fraction;
                    if enabled {
                        next_tile = self.level_tile(base, level, levels);
                    }
                }
                texel = self.texel_at(ahead, next_tile, 0, [0; 4]);
                self.inputs.texel1 = texel;
            }
            let coverage = coverage::decode(masks[x as usize]);
            self.inputs.shade = correct_shade(&values, coverage, gradients);
            let z = correct_depth(values[DEPTH], coverage, gradients);
            let (color_dither, alpha_dither) = self.dither(x, y);
            let mut count = coverage.count;
            self.combine_final(alpha_dither, &mut count);
            let read = self.read(memory, pixel);
            self.latches.memory = read;
            if let Some(pass) =
                self.depth_test(memory, pixel, z, gradients, &mut count, read.coverage)
                && let Some(color) = self.blend_one(color_dither, &pass, count, coverage.center)
            {
                self.write(
                    memory,
                    pixel,
                    color,
                    &pass,
                    count,
                    read.coverage,
                    z,
                    gradients,
                );
            }
            advance(&mut values, &gradients.step, 1);
            x += step;
        }
    }

    fn two_cycle(
        &mut self,
        memory: &mut Memory,
        masks: &[u8],
        row: Row,
        primitive: &Primitive,
        gradients: &Gradients,
    ) {
        let Row {
            y,
            mut x,
            step,
            length,
            span_length,
            mut values,
            following,
        } = row;
        let [first_stage, second_stage] = self.combine.0;
        let enabled = self.levels_enabled();
        let detailed =
            enabled || first_stage.uses_lod_fraction() || second_stage.uses_lod_fraction();
        let (base, levels, below) = (primitive.tile, primitive.levels, primitive.texture_dy);
        let texture_step = lod::texture(&gradients.step);
        let (mut tile, mut second_tile, mut last_tile) = (base, (base + 1) & 7, base);
        let mut fraction = self.inputs.lod_fraction;
        let position = lod::texture(&values);
        let current = self.divided(position);
        if detailed {
            let level = self.two_cycle_level(current, position, texture_step, below, levels);
            self.inputs.lod_fraction = level.fraction;
            if enabled {
                (tile, second_tile) = self.level_tiles(base, level, levels);
            }
        }
        let mut coverage = coverage::decode(masks[x as usize]);
        self.inputs.shade = correct_shade(&values, coverage, gradients);
        self.inputs.texel0 = self.texel_at(current, tile, 0, self.inputs.texel0);
        self.inputs.texel1 = self.texel_at(current, second_tile, 1, self.inputs.texel0);
        let (mut color_dither, mut alpha_dither) = self.dither(x, y);
        self.combine_first(alpha_dither, coverage.count);
        for index in 0..=length {
            let advanced = lod::offset(lod::texture(&values), texture_step, 1);
            let ahead = self.divided(advanced);
            let start = following.filter(|_| index == length && span_length >= 3);
            let next = if let Some(start) = start {
                let second = self.divided(start);
                let under = self.divided(lod::offset(start, below, 1));
                if detailed {
                    let level = self.level(lod::lod(second, &[under]), levels);
                    fraction = level.fraction;
                    if enabled {
                        tile = self.level_tile(base, level, levels);
                        let beside = self.divided(lod::offset(start, texture_step, 1));
                        let level = self.level(lod::lod(second, &[under, beside]), levels);
                        last_tile = self.level_tile(base, level, levels);
                    }
                }
                let texel = self.texel_at(ahead, tile, 0, [0; 4]);
                (texel, self.texel_at(second, last_tile, 0, texel))
            } else {
                if detailed {
                    let level = self.two_cycle_level(ahead, advanced, texture_step, below, levels);
                    fraction = level.fraction;
                    if enabled {
                        (tile, second_tile) = self.level_tiles(base, level, levels);
                    }
                }
                let texel = self.texel_at(ahead, tile, 0, [0; 4]);
                (texel, self.texel_at(ahead, second_tile, 1, texel))
            };
            let pixel = self.pixel(y, x);
            let z = correct_depth(values[DEPTH], coverage, gradients);
            let mut count = coverage.count;
            self.inputs.texel0 = self.inputs.texel1;
            self.inputs.texel1 = next.0;
            self.combine_final(alpha_dither, &mut count);
            let read = self.read(memory, pixel);
            let pass = self.depth_test(memory, pixel, z, gradients, &mut count, read.coverage);
            let shown = if self.modes.flag(ANTIALIAS) {
                count > 0
            } else {
                coverage.center
            };
            let pass = pass.filter(|_| shown);
            if pass.is_some() {
                self.blend_first();
            }
            self.latches.memory = read;
            x += step;
            for channel in (0..DEPTH).chain(TEXTURE..ATTRIBUTES) {
                values[channel] = values[channel].wrapping_add(gradients.step[channel]);
            }
            let mask = if index < length { masks[x as usize] } else { 0 };
            coverage = coverage::decode(mask);
            self.inputs.shade = correct_shade(&values, coverage, gradients);
            (self.inputs.texel0, self.inputs.texel1) = next;
            self.inputs.lod_fraction = fraction;
            let alpha = self.combine_first(alpha_dither, coverage.count);
            if let Some(pass) = pass
                && self.alpha_test(alpha)
            {
                let color = self.blend_second(color_dither, &pass);
                self.write(
                    memory,
                    pixel,
                    color,
                    &pass,
                    count,
                    read.coverage,
                    z,
                    gradients,
                );
            }
            (color_dither, alpha_dither) = self.dither(x, y);
            values[DEPTH] = values[DEPTH].wrapping_add(gradients.step[DEPTH]);
        }
    }

    fn noise_needed(&self) -> bool {
        let [first, second] = self.combine.0;
        let noise = match self.modes.cycle_type() {
            TWO_CYCLE => first.rgb[0] == NOISE || second.rgb[0] == NOISE,
            _ => second.rgb[0] == NOISE,
        };
        noise || self.modes.field(36, 3) == 2
    }

    fn dither(&mut self, x: i32, y: i32) -> (i32, i32) {
        let frame = self.frame;
        self.position = (x, y);
        if self.noise_needed() {
            self.inputs.noise = ((noise(x, y, frame, 0) & 7) << 6) | 0x20;
        }
        let row = if self.clip.field { y >> 1 } else { y };
        let mode = self.modes.field(36, 0xF);
        framebuffer::dither_values(mode, x, row, self.inputs.noise, &mut || {
            noise(x, y, frame, 1)
        })
    }

    fn combine_first(&mut self, alpha_dither: i32, count: u32) -> i32 {
        let raw = combiner::evaluate(&self.combine.0[0], &self.inputs);
        let mut alpha = match combiner::clamp(raw[3]) {
            0xFF => 0x100,
            alpha => alpha,
        };
        if !self.modes.flag(ALPHA_COVERAGE) {
            alpha += alpha_dither;
            if alpha & 0x100 != 0 {
                alpha = 0xFF;
            }
        } else {
            alpha = if self.modes.flag(COVERAGE_TIMES_ALPHA) {
                (alpha * count as i32 + 4) >> 3
            } else {
                (count << 5) as i32
            }
            .min(0xFF);
        }
        self.inputs.combined = [raw[0] >> 8, raw[1] >> 8, raw[2] >> 8, raw[3]];
        self.update_shade_alpha(alpha_dither);
        alpha
    }

    fn combine_final(&mut self, alpha_dither: i32, count: &mut u32) {
        let stage = self.combine.0[1];
        let raw = combiner::evaluate(&stage, &self.inputs);
        let key = self.modes.flag(KEY);
        let mut pixel = [0; 4];
        pixel[3] = match combiner::clamp(raw[3]) {
            0xFF => 0x100,
            alpha => alpha,
        };
        let source = if key {
            self.inputs.rgb_a(stage.rgb[0])
        } else {
            raw.map(|channel| channel >> 8)
        };
        for channel in 0..3 {
            pixel[channel] = combiner::clamp(source[channel]);
        }
        self.inputs.combined = [raw[0] >> 8, raw[1] >> 8, raw[2] >> 8, raw[3]];
        let scaled = (pixel[3] * *count as i32 + 4) >> 3;
        let times_alpha = self.modes.flag(COVERAGE_TIMES_ALPHA);
        if times_alpha {
            *count = ((scaled >> 5) & 0xF) as u32;
        }
        pixel[3] = if self.modes.flag(ALPHA_COVERAGE) {
            if times_alpha {
                scaled
            } else {
                (*count << 5) as i32
            }
            .min(0xFF)
        } else if key {
            combiner::key_alpha(raw, self.key_width)
        } else {
            match pixel[3] + alpha_dither {
                alpha if alpha & 0x100 != 0 => 0xFF,
                alpha => alpha,
            }
        };
        self.latches.pixel = pixel;
        self.update_shade_alpha(alpha_dither);
    }

    fn update_shade_alpha(&mut self, alpha_dither: i32) {
        self.latches.shade_alpha = match self.inputs.shade[3] + alpha_dither {
            alpha if alpha & 0x100 != 0 => 0xFF,
            alpha => alpha,
        };
    }

    fn read(&self, memory: &Memory, pixel: u32) -> framebuffer::Read {
        let enabled = self.modes.flag(IMAGE_READ);
        self.color_image
            .read(memory, pixel, enabled, self.latches.memory.color)
    }

    fn depth_test(
        &mut self,
        memory: &Memory,
        pixel: u32,
        z: u32,
        gradients: &Gradients,
        count: &mut u32,
        memory_coverage: u32,
    ) -> Option<Pass> {
        let wrapped = (memory_coverage + *count) & 8 != 0;
        let encoded = gradients.encoded as i32;
        let antialias = self.modes.flag(ANTIALIAS);
        let force = self.modes.flag(FORCE_BLEND);
        if !self.modes.flag(DEPTH_COMPARE) {
            let second = if encoded < 0xB { 4 } else { 0xF - encoded };
            self.latches.shift = Shift { first: 0, second };
            self.latches.past_shift = self.latches.shift;
            self.latches.past_slope = 0xF;
            return Some(Pass {
                blend: force || (!wrapped && antialias),
                wrapped,
            });
        }
        let (stored, hidden) = memory.read16((self.depth_image >> 1).wrapping_add(pixel));
        let raw = (i32::from(stored & 3) << 2) | i32::from(hidden);
        let shift = |from: i32| Shift {
            first: (encoded - from).clamp(0, 4),
            second: (from - encoded).clamp(0, 4),
        };
        self.latches.shift = shift(raw);
        self.latches.past_shift = shift(self.latches.past_slope);
        self.latches.past_slope = raw;
        let test = Test {
            z,
            slope: gradients.slope,
            stored,
            hidden,
        };
        let outcome = depth::compare(test, self.modes.field(10, 3), wrapped, *count);
        if let Some(coverage) = outcome.coverage {
            *count = coverage;
        }
        outcome.pass.then_some(Pass {
            blend: force || (!wrapped && antialias && outcome.farther),
            wrapped,
        })
    }

    fn alpha_test(&mut self, alpha: i32) -> bool {
        if !self.modes.flag(ALPHA_COMPARE) {
            return true;
        }
        let threshold = if self.modes.flag(RANDOM_ALPHA) {
            let (x, y) = self.position;
            noise(x, y, self.frame, 2) & 0xFF
        } else {
            self.blend_color[3]
        };
        alpha >= threshold
    }

    fn blender_color(&self, cycle: usize, input: u32) -> [i32; 3] {
        match self.modes.blender(cycle, input) {
            0 if cycle == 0 => rgb(self.latches.pixel),
            0 => self.latches.blended,
            1 => self.latches.memory.color,
            2 => rgb(self.blend_color),
            _ => rgb(self.fog_color),
        }
    }

    fn factors(&self, cycle: usize) -> Factors {
        let first = match self.modes.blender(cycle, A) {
            0 => self.latches.pixel[3],
            1 => self.fog_color[3],
            2 => self.latches.shade_alpha,
            _ => 0,
        };
        let input = self.modes.blender(cycle, B);
        let second = match input {
            0 => !first & 0xFF,
            1 => self.latches.memory.alpha,
            2 => 0xFF,
            _ => 0,
        };
        Factors {
            first,
            second,
            memory: input == MEMORY,
        }
    }

    fn blend_cycle(&self, cycle: usize, color_dither: i32, pass: &Pass) -> [i32; 3] {
        let color = if !self.modes.flag(COLOR_ON_COVERAGE) || pass.wrapped {
            let reject = self.modes.blender(cycle, A) == 0
                && self.modes.blender(cycle, B) == 0
                && self.latches.pixel[3] >= 0xFF;
            if !pass.blend || reject {
                self.blender_color(cycle, P)
            } else {
                blender::blend(
                    self.blender_color(cycle, P),
                    self.blender_color(cycle, M),
                    self.factors(cycle),
                    self.latches.shift,
                    !self.modes.flag(FORCE_BLEND),
                )
            }
        } else {
            self.blender_color(cycle, M)
        };
        match self.modes.field(38, 3) {
            NO_DITHER => color,
            mode => framebuffer::dither(mode, color, color_dither),
        }
    }

    fn blend_one(
        &mut self,
        color_dither: i32,
        pass: &Pass,
        count: u32,
        center: bool,
    ) -> Option<[i32; 3]> {
        if !self.alpha_test(self.latches.pixel[3]) {
            return None;
        }
        let shown = if self.modes.flag(ANTIALIAS) {
            count != 0
        } else {
            center
        };
        shown.then(|| self.blend_cycle(0, color_dither, pass))
    }

    fn blend_first(&mut self) {
        self.latches.blended = blender::blend(
            self.blender_color(0, P),
            self.blender_color(0, M),
            self.factors(0),
            self.latches.past_shift,
            false,
        );
    }

    fn blend_second(&self, color_dither: i32, pass: &Pass) -> [i32; 3] {
        self.blend_cycle(1, color_dither, pass)
    }

    #[allow(clippy::too_many_arguments)]
    fn write(
        &self,
        memory: &mut Memory,
        pixel: u32,
        color: [i32; 3],
        pass: &Pass,
        count: u32,
        memory_coverage: u32,
        z: u32,
        gradients: &Gradients,
    ) {
        let destination = self.modes.field(8, 3);
        let coverage = framebuffer::final_coverage(destination, pass.blend, count, memory_coverage);
        self.color_image.write(memory, pixel, color, coverage);
        if self.modes.flag(DEPTH_UPDATE) {
            let index = (self.depth_image >> 1).wrapping_add(pixel);
            let encoded = gradients.encoded;
            let value = depth::compress(z) | (encoded >> 2) as u16;
            memory.write16(index, value, (encoded & 3) as u8);
        }
    }
}

#[cfg(test)]
mod tests;
