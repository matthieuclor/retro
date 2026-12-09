use super::{
    ALPHA_COMPARE, ALPHA_COVERAGE, ANTIALIAS, COLOR_ON_COVERAGE, COVERAGE_TIMES_ALPHA,
    DEPTH_COMPARE, DEPTH_UPDATE, FILL, FORCE_BLEND, IMAGE_READ, KEY, ONE_CYCLE, PRIMITIVE_DEPTH,
    RANDOM_ALPHA, Rdp, TWO_CYCLE,
    blender::{self, Factors, MEMORY, Shift},
    combiner::{self, Rgba},
    coverage::{self, Coverage},
    depth::{self, Test},
    edge::{DEPTH, Primitive, Span},
    framebuffer::{self, Memory},
};

const P: u32 = 0;
const A: u32 = 1;
const M: u32 = 2;
const B: u32 = 3;
const NOISE: u32 = 7;
const NO_DITHER: u32 = 3;

struct Gradients {
    step: [i32; 5],
    correct_x: [i32; 5],
    correct_y: [i32; 5],
    slope: u32,
    encoded: u32,
}

struct Pass {
    blend: bool,
    wrapped: bool,
}

fn random(seed: &mut u32) -> i32 {
    *seed = seed.wrapping_mul(0x343FD).wrapping_add(0x0026_9EC3);
    ((*seed >> 16) & 0x7FFF) as i32
}

fn rgb(color: Rgba) -> [i32; 3] {
    [color[0], color[1], color[2]]
}

fn correct_shade(values: &[i32; 5], coverage: Coverage, gradients: &Gradients) -> Rgba {
    let mut shade = [0; 4];
    for (channel, output) in shade.iter_mut().enumerate() {
        let value = values[channel] >> 14;
        let corrected = if coverage.count == 8 {
            value >> 2
        } else {
            let sum = coverage.offset_x * gradients.correct_x[channel]
                + coverage.offset_y * gradients.correct_y[channel];
            ((value << 2) + sum) >> 4
        };
        *output = combiner::clamp(corrected & 0x1FF);
    }
    shade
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

fn advance(values: &mut [i32; 5], step: &[i32; 5], count: i32) {
    for (value, step) in values.iter_mut().zip(step) {
        *value = value.wrapping_add(step.wrapping_mul(count));
    }
}

fn rows(primitive: &Primitive) -> impl Iterator<Item = &Span> {
    let (first, last) = (primitive.first, primitive.last);
    primitive
        .spans
        .iter()
        .filter(move |span| span.valid && span.y >= first && span.y <= last)
}

impl Rdp {
    pub(super) fn render(&mut self, primitive: &Primitive, rdram: &mut [u8]) {
        let mut hidden = std::mem::take(&mut self.hidden);
        let mut memory = Memory::new(rdram, &mut hidden);
        match self.modes.cycle_type() {
            FILL => self.fill(primitive, &mut memory),
            ONE_CYCLE | TWO_CYCLE => self.shade(primitive, &mut memory),
            _ => {}
        }
        self.hidden = hidden;
    }

    fn pixel(&self, y: i32, x: i32) -> u32 {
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
        for span in rows(primitive) {
            let masks = coverage::masks(span, flip);
            let mut values = span.values;
            if constant {
                values[DEPTH] = self.primitive_depth;
            }
            let (length, skipped) = if flip {
                (span.left - span.right, span.right - span.unclipped)
            } else {
                (span.right - span.left, span.unclipped - span.right)
            };
            if skipped != 0 {
                advance(&mut values, &gradients.step, skipped & 0xFFF);
            }
            let start = (span.y, span.right, if flip { 1 } else { -1 });
            if two {
                self.two_cycle(memory, &masks, start, length, values, &gradients);
            } else {
                self.one_cycle(memory, &masks, start, length, values, &gradients);
            }
        }
    }

    fn one_cycle(
        &mut self,
        memory: &mut Memory,
        masks: &[u8; coverage::WIDTH],
        (y, mut x, step): (i32, i32, i32),
        length: i32,
        mut values: [i32; 5],
        gradients: &Gradients,
    ) {
        for _ in 0..=length {
            let pixel = self.pixel(y, x);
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
        masks: &[u8; coverage::WIDTH],
        (y, mut x, step): (i32, i32, i32),
        length: i32,
        mut values: [i32; 5],
        gradients: &Gradients,
    ) {
        let mut coverage = coverage::decode(masks[x as usize]);
        self.inputs.shade = correct_shade(&values, coverage, gradients);
        let (mut color_dither, mut alpha_dither) = self.dither(x, y);
        self.combine_first(alpha_dither, coverage.count);
        for index in 0..=length {
            let pixel = self.pixel(y, x);
            let z = correct_depth(values[DEPTH], coverage, gradients);
            let mut count = coverage.count;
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
            for channel in 0..DEPTH {
                values[channel] = values[channel].wrapping_add(gradients.step[channel]);
            }
            let next = if index < length { masks[x as usize] } else { 0 };
            coverage = coverage::decode(next);
            self.inputs.shade = correct_shade(&values, coverage, gradients);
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
        if self.noise_needed() {
            self.inputs.noise = ((random(&mut self.latches.seed) & 7) << 6) | 0x20;
        }
        let y = if self.clip.field { y >> 1 } else { y };
        let mode = self.modes.field(36, 0xF);
        let seed = &mut self.latches.seed;
        framebuffer::dither_values(mode, x, y, self.inputs.noise, &mut || random(seed))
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
        let bypass = [0, 1, 2].map(|channel| self.inputs.rgb_a(stage.rgb[0], channel));
        let raw = combiner::evaluate(&stage, &self.inputs);
        let key = self.modes.flag(KEY);
        let mut pixel = [0; 4];
        pixel[3] = match combiner::clamp(raw[3]) {
            0xFF => 0x100,
            alpha => alpha,
        };
        let key_alpha = combiner::key_alpha(raw, self.key_width);
        for channel in 0..3 {
            pixel[channel] = combiner::clamp(if key {
                bypass[channel]
            } else {
                raw[channel] >> 8
            });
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
            key_alpha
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
            random(&mut self.latches.seed) & 0xFF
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
