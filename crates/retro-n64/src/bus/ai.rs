use std::collections::VecDeque;

use super::{Bus, mi, vi::CPU_HZ};

const DRAM_ADDR: usize = 0;
const LENGTH: usize = 1;
const CONTROL: usize = 2;
const STATUS: usize = 3;
const DACRATE: usize = 4;

const ADDRESS_MASK: u32 = 0x00FF_FFF8;
const LENGTH_MASK: u32 = 0x0003_FFF8;
const DACRATE_MASK: u32 = 0x3FFF;
const FULL: u32 = (1 << 31) | 1;
const BUSY: u32 = 1 << 30;
const ENABLED: u32 = 1 << 25;
const FRAME: u32 = 4;
const PAGE: u32 = 0x2000;
const MAX_FRAMES: usize = 1 << 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Buffer {
    address: u32,
    length: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ai {
    dram: u32,
    current: Option<Buffer>,
    pending: Option<Buffer>,
    position: u32,
    started: bool,
    carry: bool,
    enabled: bool,
    dacrate: u32,
    elapsed: u64,
    frames: VecDeque<[i16; 2]>,
}

impl Bus {
    pub(super) fn read_ai(&self, index: usize) -> u32 {
        match index {
            STATUS => {
                let mut status = 0;
                if self.ai.pending.is_some() {
                    status |= FULL;
                }
                if self.ai.current.is_some() {
                    status |= BUSY;
                }
                if self.ai.enabled {
                    status |= ENABLED;
                }
                status
            }
            _ => self
                .ai
                .current
                .map_or(0, |buffer| buffer.length - self.ai.position),
        }
    }

    pub(super) fn write_ai(&mut self, index: usize, value: u32) {
        match index {
            DRAM_ADDR => self.ai.dram = value & ADDRESS_MASK,
            LENGTH => self.ai_enqueue(value & LENGTH_MASK),
            CONTROL => {
                self.ai.enabled = value & 1 != 0;
                self.ai_start();
            }
            STATUS => self.mi.clear(mi::AI),
            DACRATE => self.ai.dacrate = value & DACRATE_MASK,
            _ => {}
        }
    }

    pub fn audio_rate(&self) -> u32 {
        (self.vi.clock() / (u64::from(self.ai.dacrate) + 1)) as u32
    }

    pub fn drain_audio(&mut self) -> Vec<[i16; 2]> {
        self.ai.frames.drain(..).collect()
    }

    pub(super) fn ai_cycles_to_next_frame(&self) -> u64 {
        if !self.ai.enabled || self.ai.current.is_none() {
            return u64::MAX;
        }
        let period = CPU_HZ * (u64::from(self.ai.dacrate) + 1);
        period
            .saturating_sub(self.ai.elapsed)
            .div_ceil(self.vi.clock())
            .max(1)
    }

    pub(super) fn ai_tick(&mut self, cycles: u64) {
        if !self.ai.enabled || self.ai.current.is_none() {
            self.ai.elapsed = 0;
            return;
        }
        self.ai.elapsed += cycles * self.vi.clock();
        let period = CPU_HZ * (u64::from(self.ai.dacrate) + 1);
        while let Some(buffer) = self.ai.current
            && self.ai.elapsed >= period
        {
            self.ai.elapsed -= period;
            self.ai_play(buffer);
        }
    }

    fn ai_play(&mut self, buffer: Buffer) {
        let address = (buffer.address + self.ai.position) as usize;
        let mut bytes = [0; FRAME as usize];
        if let Some(source) = self.rdram.view(address..address + FRAME as usize) {
            bytes.copy_from_slice(source);
        }
        if self.ai.frames.len() == MAX_FRAMES {
            self.ai.frames.pop_front();
        }
        self.ai.frames.push_back([
            i16::from_be_bytes([bytes[0], bytes[1]]),
            i16::from_be_bytes([bytes[2], bytes[3]]),
        ]);
        self.ai.position += FRAME;
        if self.ai.position >= buffer.length {
            self.ai.carry = (buffer.address + buffer.length).is_multiple_of(PAGE);
            self.ai.current = self.ai.pending.take().map(|next| self.carried(next));
            self.ai.position = 0;
            self.ai.started = false;
            self.ai_start();
        }
    }

    fn ai_enqueue(&mut self, length: u32) {
        if length == 0 {
            return;
        }
        let buffer = Buffer {
            address: self.ai.dram,
            length,
        };
        if self.ai.current.is_none() {
            self.ai.current = Some(self.carried(buffer));
            self.ai.position = 0;
            self.ai.started = false;
            self.ai_start();
        } else if self.ai.pending.is_none() {
            self.ai.pending = Some(buffer);
        }
    }

    fn carried(&mut self, buffer: Buffer) -> Buffer {
        if !std::mem::take(&mut self.ai.carry) {
            return buffer;
        }
        Buffer {
            address: (buffer.address + PAGE) & ADDRESS_MASK,
            ..buffer
        }
    }

    fn ai_start(&mut self) {
        if self.ai.enabled && self.ai.current.is_some() && !self.ai.started {
            self.ai.started = true;
            self.mi.raise(mi::AI);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        RamSize,
        bus::{Bus, Interface, tests::test_rom},
    };

    const AI: u32 = 0x0450_0000;
    const PERIOD: u64 = 2;

    fn bus() -> Bus {
        let mut bus = Bus::new(&test_rom(), RamSize::Base);
        bus.write_u32(AI + 0x10, 47);
        bus
    }

    fn cycles(frames: u64) -> u64 {
        frames * 93_750_000 * 48 / 48_681_818 + PERIOD
    }

    fn queue(bus: &mut Bus, address: u32, length: u32) {
        bus.write_u32(AI, address);
        bus.write_u32(AI + 4, length);
    }

    #[test]
    fn derives_the_sample_rate_from_the_video_clock() {
        let mut bus = bus();
        assert_eq!(bus.audio_rate(), 1_014_204);

        bus.write_u32(AI + 0x10, 1103);
        bus.write_u32(AI + 0x14, 0xFF);

        assert_eq!(bus.audio_rate(), 44_095);
    }

    #[test]
    fn plays_big_endian_stereo_frames_at_the_dac_rate() {
        let mut bus = bus();
        bus.write_u64(0x1000, 0x7FFF_8000_0001_FFFF);
        bus.write_u32(AI + 8, 1);
        queue(&mut bus, 0x1000, 8);

        bus.tick(cycles(1));
        assert_eq!(bus.drain_audio(), vec![[0x7FFF, -0x8000]]);
        assert_eq!(bus.read_u32(AI + 4), 4);

        bus.tick(cycles(1));
        assert_eq!(bus.drain_audio(), vec![[1, -1]]);
        assert_eq!(bus.read_u32(AI + 0x0C), 1 << 25);
        assert_eq!(bus.read_u32(AI + 8), 0);
    }

    #[test]
    fn raises_the_interrupt_when_each_buffer_starts() {
        let mut bus = bus();
        queue(&mut bus, 0x1000, 8);
        assert_eq!(bus.register(Interface::Mi, 2), 0);
        assert_eq!(bus.read_u32(AI + 0x0C), 1 << 30);

        bus.write_u32(AI + 8, 1);
        assert_eq!(bus.register(Interface::Mi, 2), 1 << 2);
        queue(&mut bus, 0x2000, 8);
        queue(&mut bus, 0x3000, 8);
        assert_eq!(
            bus.read_u32(AI + 0x0C),
            (1 << 31) | (1 << 30) | (1 << 25) | 1
        );

        bus.write_u32(AI + 0x0C, 0);
        assert_eq!(bus.register(Interface::Mi, 2), 0);

        bus.tick(cycles(2));
        assert_eq!(bus.register(Interface::Mi, 2), 1 << 2);
        assert_eq!(bus.read_u32(AI + 0x0C), (1 << 30) | (1 << 25));

        bus.tick(cycles(2));
        assert_eq!(bus.read_u32(AI + 0x0C), 1 << 25);
        assert_eq!(bus.drain_audio().len(), 4);
    }

    #[test]
    fn waits_while_the_dma_is_disabled() {
        let mut bus = bus();
        queue(&mut bus, 0x1000, 8);

        bus.tick(cycles(4));
        queue(&mut bus, 0x1000, 4);

        assert!(bus.drain_audio().is_empty());
        assert_eq!(bus.read_u32(AI + 0x10), 8);
    }

    #[test]
    fn skips_a_page_after_a_buffer_ending_on_an_8k_boundary() {
        let mut bus = bus();
        bus.write_u64(0x5000, 0x0001_0002_0001_0002);
        bus.write_u64(0x3000, 0x0003_0004_0003_0004);
        bus.write_u32(AI + 8, 1);
        queue(&mut bus, 0x1FF8, 8);
        queue(&mut bus, 0x3000, 8);

        bus.tick(cycles(4));
        queue(&mut bus, 0x3000, 8);
        bus.tick(cycles(2));

        assert_eq!(
            bus.drain_audio(),
            vec![[0, 0], [0, 0], [1, 2], [1, 2], [3, 4], [3, 4]]
        );
    }

    #[test]
    fn carries_into_a_buffer_queued_after_the_boundary() {
        let mut bus = bus();
        bus.write_u64(0x5000, 0x0005_0006_0005_0006);
        bus.write_u32(AI + 8, 1);
        queue(&mut bus, 0x1FF8, 8);

        bus.tick(cycles(2));
        queue(&mut bus, 0x3000, 8);
        bus.tick(cycles(2));

        assert_eq!(bus.drain_audio(), vec![[0, 0], [0, 0], [5, 6], [5, 6]]);
    }

    #[test]
    fn keeps_only_the_latest_frames() {
        let mut bus = bus();
        bus.write_u32(AI + 0x10, 0);
        bus.write_u32(AI + 8, 1);
        queue(&mut bus, 0x0007_FFF8, 0x3_FFF8);
        queue(&mut bus, 0x0007_FFF8, 0x3_FFF8);

        bus.tick(0x2_0000 * 2);

        assert_eq!(bus.drain_audio().len(), super::MAX_FRAMES);
    }

    #[test]
    fn reads_zero_past_the_end_of_rdram() {
        let mut bus = bus();
        bus.write_u32(AI + 8, 1);
        queue(&mut bus, 0x00FF_FFF8, 8);

        bus.tick(cycles(1));

        assert_eq!(bus.drain_audio(), vec![[0, 0]]);
    }
}
