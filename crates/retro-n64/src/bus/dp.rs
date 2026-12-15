use std::collections::VecDeque;

use super::{Bus, mi};
use crate::rdp::Effects;

const START: usize = 0;
const END: usize = 1;
const CURRENT: usize = 2;
const STATUS: usize = 3;
const CLOCK: usize = 4;

const ADDRESS_MASK: u32 = 0x00FF_FFF8;
const DMEM_MASK: u32 = 0xFF8;
const XBUS: u32 = 1;
const FREEZE: u32 = 1 << 1;
const FLUSH: u32 = 1 << 2;
const GCLK: u32 = 1 << 3;
const PIPE_BUSY: u32 = 1 << 5;
const COMMAND_BUSY: u32 = 1 << 6;
const BUFFER_READY: u32 = 1 << 7;
const SATURATED_CLOCK: u32 = 0x00FF_FFFF;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dp {
    start: u32,
    end: u32,
    current: u32,
    status: u32,
    busy_until: u64,
    interrupts: VecDeque<u64>,
}

impl Bus {
    pub(super) fn read_dp(&self, index: usize) -> u32 {
        match index {
            START => self.dp.start,
            END => self.dp.end,
            CURRENT => self.dp.current,
            STATUS => self.dp.status | BUFFER_READY | self.busy_status(),
            CLOCK => SATURATED_CLOCK,
            _ => 0,
        }
    }

    pub(super) fn write_dp(&mut self, index: usize, value: u32) {
        match index {
            START => {
                self.dp.start = value & ADDRESS_MASK;
                self.dp.current = self.dp.start;
            }
            END => {
                self.dp.end = value & ADDRESS_MASK;
                self.run_commands();
            }
            STATUS => {
                let mut status = self.dp.status;
                for (position, bit) in [XBUS, FREEZE, FLUSH].into_iter().enumerate() {
                    let clear = value & (1 << (position * 2)) != 0;
                    let set = value & (1 << (position * 2 + 1)) != 0;
                    status = match (clear, set) {
                        (true, false) => status & !bit,
                        (false, true) => status | bit,
                        _ => status,
                    };
                }
                let thawed = self.dp.status & !status & FREEZE != 0;
                self.dp.status = status;
                if thawed {
                    self.run_commands();
                }
            }
            _ => {}
        }
    }

    pub(super) fn dp_tick(&mut self) {
        while self
            .dp
            .interrupts
            .front()
            .is_some_and(|&at| at <= self.elapsed)
        {
            self.dp.interrupts.pop_front();
            self.mi.raise(mi::DP);
        }
    }

    pub(super) fn dp_cycles_to_completion(&self) -> u64 {
        self.dp
            .interrupts
            .front()
            .map_or(u64::MAX, |&at| at - self.elapsed)
    }

    fn busy_status(&self) -> u32 {
        if self.dp.busy_until > self.now() {
            GCLK | PIPE_BUSY | COMMAND_BUSY
        } else {
            0
        }
    }

    fn occupy(&mut self, clocks: u64) {
        self.dp.busy_until = self.dp.busy_until.max(self.now()) + clocks * 3 / 2;
    }

    fn finish(&mut self) {
        self.sync();
        if self.dp.busy_until <= self.elapsed {
            self.mi.raise(mi::DP);
            return;
        }
        self.dp.interrupts.push_back(self.dp.busy_until);
        self.next_event = self.next_event.min(self.dp_cycles_to_completion());
    }

    fn run_commands(&mut self) {
        while self.dp.current < self.dp.end && self.dp.status & FREEZE == 0 {
            let address = self.dp.current;
            let word = if self.dp.status & XBUS != 0 {
                let offset = (address & DMEM_MASK) as usize;
                u64::from_be_bytes(self.dmem[offset..offset + 8].try_into().unwrap())
            } else {
                self.rdram
                    .load(address as usize)
                    .map_or(0, u64::from_be_bytes)
            };
            self.dp.current += 8;
            let footprint = self.footprint.push(word);
            if let Some(recorder) = &mut self.recorder {
                for range in footprint.iter().flat_map(Effects::ranges) {
                    recorder.sync(self.rdram.whole(), range);
                }
                recorder.word(word);
            }
            if let (Some(stream), Some(rdp), Some(effects)) =
                (&mut self.stream, &mut self.rdp, &footprint)
            {
                stream.command(&mut self.rdram, rdp, effects);
            }
            if let Some(effects) = &footprint {
                self.rdram.issue(effects);
                for range in effects.writes.iter().flatten() {
                    self.touch(range.start, range.len());
                }
                self.occupy(effects.clocks);
                if effects.sync {
                    self.finish();
                }
            }
            match &mut self.rdp {
                Some(rdp) => {
                    if rdp.push(word, self.rdram.cells()) && self.stream.is_none() {
                        self.rdram.complete();
                        if let Some(recorder) = &mut self.recorder {
                            for range in footprint
                                .iter()
                                .flat_map(|effects| effects.writes.iter().flatten())
                            {
                                recorder.written(self.rdram.whole(), range.clone());
                            }
                        }
                    }
                }
                None => self.rdram.queue(word),
            }
        }
        self.rdram.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        RamSize,
        bus::{Interface, tests::test_rom},
    };

    const DP: u32 = 0x0410_0000;
    const COMMANDS: [u64; 6] = [
        0x2D00_0000_0050_0050,
        0x2F30_0000_0000_0000,
        0x3F10_0003_0000_0000,
        0x3700_0000_AABB_CCDD,
        0x3600_C000_0000_0000,
        0x2900_0000_0000_0000,
    ];

    fn bus() -> Bus {
        Bus::new(&test_rom(), RamSize::Base)
    }

    fn load(bus: &mut Bus, base: u32) {
        for (index, word) in COMMANDS.iter().enumerate() {
            bus.write_u64(base + index as u32 * 8, *word);
        }
    }

    #[test]
    fn runs_commands_from_rdram_and_raises_the_dp_interrupt() {
        let mut bus = bus();
        load(&mut bus, 0x1000);

        bus.write_u32(DP, 0x8000_1000);
        bus.write_u32(DP + 4, 0x1000 + 48);

        assert_eq!(bus.read_u64(0), 0xAABB_CCDD_AABB_CCDD);
        assert_eq!(bus.register(Interface::Mi, 2), 0);
        assert_eq!(
            bus.read_u32(DP + 12),
            GCLK | PIPE_BUSY | COMMAND_BUSY | BUFFER_READY
        );
        assert_eq!(bus.cycles_to_next_event(), 27);

        bus.tick(27);

        assert_eq!(bus.register(Interface::Mi, 2), mi::DP);
        assert_eq!(bus.read_u32(DP + 12), BUFFER_READY);
        assert_eq!(
            (0..3)
                .map(|index| bus.read_u32(DP + index * 4))
                .collect::<Vec<_>>(),
            [0x1000, 0x1030, 0x1030]
        );
    }

    #[test]
    fn streams_commands_after_the_cpu_writes_they_depend_on() {
        use crate::stream::tests::decode;

        let mut bus = bus();
        bus.write_u32(0, 0x1234_5678);
        assert!(bus.stream_rdp());
        assert!(bus.stream_rdp());
        bus.spawn_rdp();
        load(&mut bus, 0x1000);
        bus.write_u64(0x1030, 0x3F10_0003_0000_4000);
        bus.write_u64(0x1038, COMMANDS[4]);

        bus.write_u32(DP, 0x1000);
        bus.write_u32(DP + 4, 0x1000 + 48);
        bus.write_u32(0x4000, 0x9ABC_DEF0);
        bus.write_u32(DP + 4, 0x1000 + 64);
        bus.tick(60);
        bus.stream_field();

        assert_eq!(bus.read_u64(0), 0x1234_5678_0000_0000);
        assert_eq!(bus.register(Interface::Mi, 2), mi::DP);
        let records = decode(&bus.take_stream());
        assert_eq!(records.len(), 3);
        let (first, second) = (records[0].batch().unwrap(), records[1].batch().unwrap());
        let scan = records[2].field().unwrap();
        assert_eq!(first.uploads[0].0, 0);
        assert_eq!(first.uploads[0].1[..4], [0x12, 0x34, 0x56, 0x78]);
        assert_eq!(first.words[1].len(), second.words[1].len());
        assert_eq!(
            second.uploads,
            [(0x4000, [&[0x9A, 0xBC, 0xDE, 0xF0][..], &[0; 60]].concat())]
        );
        assert_eq!(first.writes[0], 0);
        assert_eq!(second.writes[0], 0x4000);
        assert_eq!(scan, [0; 9]);

        bus.write_back(2, 0, &[0xAA, 0xBB]);
        assert_eq!(bus.read_u32(0), 0xAABB_5678);
    }

    #[test]
    fn refuses_to_stream_once_the_rdp_thread_runs() {
        let mut bus = bus();
        bus.spawn_rdp();

        assert!(!bus.stream_rdp());
        bus.stream_field();
        assert!(bus.take_stream().is_empty());
    }

    #[test]
    fn runs_commands_on_the_rdp_thread() {
        let mut bus = bus();
        bus.spawn_rdp();
        bus.spawn_rdp();
        load(&mut bus, 0x1000);

        bus.write_u32(DP, 0x8000_1000);
        bus.write_u32(DP + 4, 0x1000 + 48);
        bus.tick(27);

        assert_eq!(bus.read_u64(0), 0xAABB_CCDD_AABB_CCDD);
        assert_eq!(bus.register(Interface::Mi, 2), mi::DP);
    }

    #[test]
    fn assembles_commands_longer_than_a_word() {
        let mut bus = bus();
        let words = [0x0800_0000_0000_0000, 0, 0, 0, 0x2900_0000_0000_0000];
        for (index, word) in words.into_iter().enumerate() {
            bus.write_u64(0x1000 + index as u32 * 8, word);
        }

        bus.write_u32(DP, 0x1000);
        bus.write_u32(DP + 4, 0x1000 + 40);
        bus.tick(24);

        assert_eq!(bus.register(Interface::Mi, 2), mi::DP);
    }

    #[test]
    fn runs_commands_from_dmem_over_the_xbus() {
        let mut bus = bus();
        load(&mut bus, 0x0400_0100);
        bus.write_u32(DP + 12, 2);

        bus.write_u32(DP, 0x100);
        bus.write_u32(DP + 4, 0x100 + 48);
        bus.tick(27);

        assert_eq!(bus.read_u32(0), 0xAABB_CCDD);
        assert_eq!(bus.read_u32(DP + 12), XBUS | BUFFER_READY);
    }

    #[test]
    fn raises_each_full_sync_once_the_work_before_it_is_done() {
        let mut bus = bus();
        load(&mut bus, 0x1000);
        bus.write_u64(0x1000 + 48, COMMANDS[4]);
        bus.write_u64(0x1000 + 56, COMMANDS[5]);

        bus.write_u32(DP, 0x1000);
        bus.write_u32(DP + 4, 0x1000 + 64);
        bus.tick(27);
        bus.write_u32(0x0430_0000, 1 << 11);

        assert_eq!(bus.register(Interface::Mi, 2), 0);
        assert_eq!(bus.cycles_to_next_event(), 27);

        bus.tick(27);

        assert_eq!(bus.register(Interface::Mi, 2), mi::DP);
    }

    #[test]
    fn raises_a_full_sync_without_prior_work_at_once() {
        let mut bus = bus();
        bus.write_u64(0x1000, COMMANDS[5]);

        bus.write_u32(DP, 0x1000);
        bus.write_u32(DP + 4, 0x1000 + 8);

        assert_eq!(bus.register(Interface::Mi, 2), mi::DP);
    }

    #[test]
    fn holds_commands_while_frozen_and_runs_them_once_thawed() {
        let mut bus = bus();
        bus.write_u64(0x1000, COMMANDS[5]);
        bus.write_u32(DP + 12, 8);

        bus.write_u32(DP, 0x1000);
        bus.write_u32(DP + 4, 0x1000 + 8);

        assert_eq!(bus.register(Interface::Mi, 2), 0);
        assert_eq!(bus.read_u32(DP + 8), 0x1000);

        bus.write_u32(DP + 12, 32);
        assert_eq!(bus.register(Interface::Mi, 2), 0);

        bus.write_u32(DP + 12, 4);

        assert_eq!(bus.register(Interface::Mi, 2), mi::DP);
        assert_eq!(bus.read_u32(DP + 8), 0x1008);
    }

    #[test]
    fn reads_nothing_beyond_rdram() {
        let mut bus = bus();

        bus.write_u32(DP, 0x00FF_FFF0);
        bus.write_u32(DP + 4, 0x00FF_FFF8);

        assert_eq!(bus.register(Interface::Mi, 2), 0);
    }

    #[test]
    fn reports_a_saturated_clock_counter() {
        let mut bus = bus();

        bus.tick(300);
        assert_eq!(bus.read_u32(DP + 16), SATURATED_CLOCK);

        bus.write_u32(DP + 12, 1 << 9);
        assert_eq!(bus.read_u32(DP + 16), SATURATED_CLOCK);
    }

    #[test]
    fn toggles_status_bits_in_pairs() {
        let mut bus = bus();

        bus.write_u32(DP + 12, 0b10_10_10);
        assert_eq!(bus.read_u32(DP + 12), 0b111 | BUFFER_READY);

        bus.write_u32(DP + 12, 0b01_01_11);
        assert_eq!(bus.read_u32(DP + 12), 0b001 | BUFFER_READY);

        bus.write_u32(DP + 20, 1);
        assert_eq!(bus.read_u32(DP + 20), 0);
    }
}
