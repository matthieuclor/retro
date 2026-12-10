const CTRL: usize = 0;
const V_INTR: usize = 3;
const V_CURRENT: usize = 4;
const V_TOTAL: usize = 6;
const H_TOTAL: usize = 7;

pub const CPU_HZ: u64 = 93_750_000;
pub const VI_HZ: u64 = 48_681_818;
const DEFAULT_H_TOTAL: u64 = 3093;
const DEFAULT_V_TOTAL: u32 = 0x20D;
const TYPE: u32 = 0b11;
const SERRATE: u32 = 1 << 6;
const HALF_LINE: u32 = 0x3FE;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Vi {
    registers: [u32; 16],
    elapsed: u64,
}

impl Vi {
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

    fn line_cycles(&self) -> u64 {
        let h_total = match u64::from(self.registers[H_TOTAL] & 0xFFF) {
            0 => DEFAULT_H_TOTAL,
            value => value,
        };
        (h_total + 1) * CPU_HZ / VI_HZ
    }

    fn next_line(&mut self) -> bool {
        let total = match self.registers[V_TOTAL] & 0x3FF {
            0 => DEFAULT_V_TOTAL,
            value => value,
        };
        let current = self.registers[V_CURRENT];
        let mut field = current & 1;
        let mut half_line = (current & HALF_LINE) + 2;
        if half_line > total {
            half_line = 0;
            if self.registers[CTRL] & SERRATE != 0 {
                field ^= 1;
            }
        }
        self.registers[V_CURRENT] = half_line | field;
        self.registers[CTRL] & TYPE != 0 && half_line == self.registers[V_INTR] & HALF_LINE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: u64 = (DEFAULT_H_TOTAL + 1) * CPU_HZ / VI_HZ;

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
    fn keeps_counting_when_v_current_is_written() {
        let mut vi = Vi::default();
        vi.tick(LINE);

        assert!(vi.write(V_CURRENT, 0));
        assert!(!vi.write(1, 0x0010_0000));
        assert_eq!(vi.read(V_CURRENT), 2);
        assert_eq!(vi.read(1), 0x0010_0000);
    }
}
