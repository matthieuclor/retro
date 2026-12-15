use crate::{Frame, rdram::Rdram};

const CTRL: usize = 0;
const ORIGIN: usize = 1;
const WIDTH: usize = 2;
const V_INTR: usize = 3;
const V_CURRENT: usize = 4;
const V_TOTAL: usize = 6;
const H_TOTAL: usize = 7;
const H_VIDEO: usize = 9;
const V_VIDEO: usize = 10;
const X_SCALE: usize = 12;
const Y_SCALE: usize = 13;

pub const CPU_HZ: u64 = 93_750_000;
pub const NTSC_CLOCK: u64 = 48_681_818;
pub const PAL_CLOCK: u64 = 49_656_530;
pub const MPAL_CLOCK: u64 = 48_628_322;
const DEFAULT_H_TOTAL: u64 = 3093;
const DEFAULT_V_TOTAL: u32 = 0x20D;
const TYPE: u32 = 0b11;
const SERRATE: u32 = 1 << 6;
const HALF_LINE: u32 = 0x3FE;
const RGBA5551: u32 = 2;
const RGBA8888: u32 = 3;
const FRACTION: u32 = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    width: usize,
    height: usize,
    bytes: usize,
    origin: usize,
    end: usize,
    line: usize,
    x: (u32, u32),
    y: (u32, u32),
}

impl Scan {
    pub fn words(&self) -> [u32; 9] {
        [
            self.width as u32,
            self.height as u32,
            self.bytes as u32,
            self.origin as u32,
            self.line as u32,
            self.x.0,
            self.x.1,
            self.y.0,
            self.y.1,
        ]
    }

    pub fn range(&self) -> std::ops::Range<usize> {
        self.origin..self.end
    }

    pub fn render(&self, memory: &[u8], base: usize, size: usize) -> Frame {
        let (x_offset, x_step) = self.x;
        let (y_offset, y_step) = self.y;
        let bytes = self.bytes;
        let mut pixels = Vec::with_capacity(self.width * self.height * 4);
        for y in 0..self.height {
            let row = ((y_offset + y as u32 * y_step) >> FRACTION) as usize * self.line;
            for x in 0..self.width {
                let column = ((x_offset + x as u32 * x_step) >> FRACTION) as usize;
                let address = self.origin + (row + column) * bytes;
                let word = (0..bytes).fold(0u32, |word, index| {
                    word << 8 | u32::from(memory[(address + index) % size - base])
                });
                pixels.extend_from_slice(&color(word, bytes));
            }
        }
        Frame {
            width: self.width,
            height: self.height,
            pixels,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vi {
    registers: [u32; 16],
    elapsed: u64,
    fields: u64,
    clock: u64,
}

impl Default for Vi {
    fn default() -> Self {
        Self {
            registers: [0; 16],
            elapsed: 0,
            fields: 0,
            clock: NTSC_CLOCK,
        }
    }
}

impl Vi {
    pub(crate) fn with_registers(registers: [u32; 16]) -> Self {
        Self {
            registers,
            ..Self::default()
        }
    }

    pub(crate) fn registers(&self) -> [u32; 16] {
        self.registers
    }

    pub fn clock(&self) -> u64 {
        self.clock
    }

    pub fn set_clock(&mut self, clock: u64) {
        self.clock = clock;
    }

    pub fn field_rate(&self) -> f64 {
        let cycles = self.line_cycles() * (u64::from(self.v_total()) / 2 + 1);
        CPU_HZ as f64 / cycles as f64
    }

    pub fn read(&self, index: usize) -> u32 {
        self.registers[index]
    }

    pub fn write(&mut self, index: usize, value: u32) -> bool {
        if index == V_CURRENT {
            return true;
        }
        self.registers[index] = value;
        false
    }

    pub fn fields(&self) -> u64 {
        self.fields
    }

    pub fn frame(&self, rdram: &Rdram) -> Option<Frame> {
        let scan = self.scan()?;
        let size = rdram.len();
        Some(match rdram.view(scan.range()) {
            Some(memory) => scan.render(memory, scan.origin, size),
            None => scan.render(rdram.view(0..size).unwrap_or_default(), 0, size),
        })
    }

    pub fn scan(&self) -> Option<Scan> {
        let ctrl = self.registers[CTRL];
        let bytes = match ctrl & TYPE {
            RGBA5551 => 2,
            RGBA8888 => 4,
            _ => return None,
        };
        let (h_start, h_end) = pair(self.registers[H_VIDEO], 0x3FF);
        let (v_start, v_end) = pair(self.registers[V_VIDEO], 0x3FF);
        let (x_offset, x_scale) = pair(self.registers[X_SCALE], 0xFFF);
        let (y_offset, mut y_scale) = pair(self.registers[Y_SCALE], 0xFFF);
        let mut lines = v_end.saturating_sub(v_start) / 2;
        if ctrl & SERRATE != 0 {
            lines *= 2;
            y_scale /= 2;
        }
        let (width, x_step) = axis(h_end.saturating_sub(h_start), x_scale);
        let (height, y_step) = axis(lines, y_scale);
        if width == 0 || height == 0 {
            return None;
        }
        let origin = (self.registers[ORIGIN] & 0x00FF_FFFF) as usize;
        let line = (self.registers[WIDTH] & 0xFFF) as usize;
        let last_row = ((y_offset + (height as u32 - 1) * y_step) >> FRACTION) as usize * line;
        let last_column = ((x_offset + (width as u32 - 1) * x_step) >> FRACTION) as usize;
        Some(Scan {
            width,
            height,
            bytes,
            origin,
            end: origin + (last_row + last_column + 1) * bytes,
            line,
            x: (x_offset, x_step),
            y: (y_offset, y_step),
        })
    }
    pub fn tick(&mut self, cycles: u64) -> bool {
        self.elapsed += cycles;
        let line = self.line_cycles();
        let mut interrupt = false;
        while self.elapsed >= line {
            self.elapsed -= line;
            interrupt |= self.next_line();
        }
        interrupt
    }

    pub fn cycles_to_next_line(&self) -> u64 {
        self.line_cycles() - self.elapsed
    }

    fn line_cycles(&self) -> u64 {
        let h_total = match u64::from(self.registers[H_TOTAL] & 0xFFF) {
            0 => DEFAULT_H_TOTAL,
            value => value,
        };
        (h_total + 1) * CPU_HZ / self.clock
    }

    fn v_total(&self) -> u32 {
        match self.registers[V_TOTAL] & 0x3FF {
            0 => DEFAULT_V_TOTAL,
            value => value,
        }
    }

    fn next_line(&mut self) -> bool {
        let total = self.v_total();
        let current = self.registers[V_CURRENT];
        let mut field = current & 1;
        let mut half_line = (current & HALF_LINE) + 2;
        if half_line > total {
            half_line = 0;
            self.fields += 1;
            if self.registers[CTRL] & SERRATE != 0 {
                field ^= 1;
            }
        }
        self.registers[V_CURRENT] = half_line | field;
        self.registers[CTRL] & TYPE != 0 && half_line == self.registers[V_INTR] & HALF_LINE
    }
}

fn pair(value: u32, mask: u32) -> (u32, u32) {
    (value >> 16 & mask, value & mask)
}

fn axis(dots: u32, scale: u32) -> (usize, u32) {
    let step = scale.max(1 << FRACTION);
    ((dots * scale / step) as usize, step)
}

fn color(word: u32, bytes: usize) -> [u8; 4] {
    if bytes == 4 {
        let [red, green, blue, _] = word.to_be_bytes();
        return [red, green, blue, 0xFF];
    }
    let expand = |shift: u32| {
        let value = (word >> shift & 0x1F) as u8;
        value << 3 | value >> 2
    };
    [expand(11), expand(6), expand(1), 0xFF]
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: u64 = (DEFAULT_H_TOTAL + 1) * CPU_HZ / NTSC_CLOCK;

    #[test]
    fn advances_two_half_lines_per_ntsc_line() {
        let mut vi = Vi::default();

        assert_eq!(LINE, 5958);
        assert!(!vi.tick(LINE - 1));
        assert_eq!(vi.read(V_CURRENT), 0);
        vi.tick(1);
        assert_eq!(vi.read(V_CURRENT), 2);
        vi.tick(LINE * 3);
        assert_eq!(vi.read(V_CURRENT), 8);
    }

    #[test]
    fn wraps_after_the_last_half_line() {
        let mut vi = Vi::default();
        vi.write(V_TOTAL, 9);

        vi.tick(LINE * 5);

        assert_eq!(vi.read(V_CURRENT), 0);
    }

    #[test]
    fn alternates_fields_when_interlaced() {
        let mut vi = Vi::default();
        vi.write(CTRL, SERRATE);
        vi.write(V_TOTAL, 3);

        vi.tick(LINE * 2);
        assert_eq!(vi.read(V_CURRENT), 1);
        vi.tick(LINE);
        assert_eq!(vi.read(V_CURRENT), 3);
    }

    #[test]
    fn raises_the_interrupt_on_the_requested_half_line() {
        let mut vi = Vi::default();
        vi.write(V_INTR, 4);

        assert!(!vi.tick(LINE * 2));

        vi.write(CTRL, 2);
        vi.write(V_TOTAL, 9);
        assert!(vi.tick(LINE * 5));
        assert!(!vi.tick(LINE));
    }

    #[test]
    fn uses_the_programmed_line_length() {
        let mut vi = Vi::default();
        vi.write(H_TOTAL, 0x0015_0063);

        vi.tick(191);
        assert_eq!(vi.read(V_CURRENT), 0);
        vi.tick(1);

        assert_eq!(vi.read(V_CURRENT), 2);
    }

    #[test]
    fn counts_the_fields_drawn_by_the_beam() {
        let mut vi = Vi::default();
        vi.write(V_TOTAL, 3);

        vi.tick(LINE * 5);

        assert_eq!(vi.fields(), 2);
    }

    fn scanned(registers: &[(usize, u32)], rdram: &[u8]) -> Option<Frame> {
        let mut vi = Vi::default();
        for &(index, value) in registers {
            vi.write(index, value);
        }
        vi.frame(&Rdram::from(rdram))
    }

    #[test]
    fn shows_nothing_while_blank_or_empty() {
        let rdram = [0; 16];

        assert_eq!(scanned(&[(H_VIDEO, 4), (V_VIDEO, 4)], &rdram), None);
        assert_eq!(
            scanned(&[(CTRL, 1), (H_VIDEO, 4), (V_VIDEO, 4)], &rdram),
            None
        );
        assert_eq!(
            scanned(&[(CTRL, 3), (V_VIDEO, 4), (X_SCALE, 0x400)], &rdram),
            None
        );
        assert_eq!(
            scanned(
                &[(CTRL, 3), (H_VIDEO, 4), (X_SCALE, 0x400), (Y_SCALE, 0x400)],
                &rdram
            ),
            None
        );
        assert_eq!(
            scanned(
                &[(CTRL, 3), (H_VIDEO, 0x0004_0002), (V_VIDEO, 0x0004_0002)],
                &rdram
            ),
            None
        );
    }

    #[test]
    fn scales_a_true_color_framebuffer_from_its_offset() {
        let rdram: Vec<u8> = (0..64).collect();
        let registers = [
            (CTRL, RGBA8888),
            (ORIGIN, 0xFF00_0004),
            (WIDTH, 3),
            (H_VIDEO, 0x0010_0014),
            (V_VIDEO, 0x0020_0024),
            (X_SCALE, 0x0400_0200),
            (Y_SCALE, 0x0000_0800),
        ];

        let frame = scanned(&registers, &rdram).unwrap();
        let mut vi = Vi::default();
        for (index, value) in registers {
            vi.write(index, value);
        }

        assert_eq!(
            vi.scan().unwrap().words(),
            [2, 2, 4, 4, 3, 0x400, 0x400, 0, 0x800]
        );
        assert_eq!((frame.width, frame.height), (2, 2));
        assert_eq!(
            frame.pixels,
            [
                8, 9, 10, 0xFF, 12, 13, 14, 0xFF, 32, 33, 34, 0xFF, 36, 37, 38, 0xFF
            ]
        );
    }

    #[test]
    fn weaves_both_fields_when_interlaced() {
        let rdram: Vec<u8> = (0..16).collect();
        let registers = [
            (CTRL, RGBA8888 | SERRATE),
            (WIDTH, 1),
            (H_VIDEO, 1),
            (V_VIDEO, 4),
            (X_SCALE, 0x400),
            (Y_SCALE, 0x800),
        ];

        let frame = scanned(&registers, &rdram).unwrap();

        assert_eq!((frame.width, frame.height), (1, 4));
        assert_eq!(frame.pixels[4..8], [4, 5, 6, 0xFF]);
    }

    #[test]
    fn wraps_reads_past_the_end_of_rdram() {
        let rdram = [0xF8, 0x3F];
        let registers = [
            (CTRL, RGBA5551),
            (ORIGIN, 2),
            (H_VIDEO, 1),
            (V_VIDEO, 2),
            (X_SCALE, 0x400),
            (Y_SCALE, 0x400),
        ];

        let frame = scanned(&registers, &rdram).unwrap();

        assert_eq!(frame.pixels, [0xFF, 0, 0xFF, 0xFF]);
    }

    #[test]
    fn times_lines_and_fields_with_the_video_clock() {
        let mut vi = Vi::default();
        assert_eq!(vi.clock(), NTSC_CLOCK);
        assert!(
            (vi.field_rate() - 59.83).abs() < 0.01,
            "{}",
            vi.field_rate()
        );

        vi.set_clock(PAL_CLOCK);
        vi.write(H_TOTAL, 0x0015_0C69);
        vi.write(V_TOTAL, 0x271);

        assert_eq!(vi.cycles_to_next_line(), 3178 * CPU_HZ / PAL_CLOCK);
        assert!(
            (vi.field_rate() - 49.93).abs() < 0.01,
            "{}",
            vi.field_rate()
        );
    }

    #[test]
    fn keeps_counting_when_v_current_is_written() {
        let mut vi = Vi::default();
        vi.tick(LINE);

        assert!(vi.write(V_CURRENT, 0));
        assert!(!vi.write(1, 0x0010_0000));
        assert_eq!(vi.read(V_CURRENT), 2);
        assert_eq!(vi.read(1), 0x0010_0000);
    }
}
