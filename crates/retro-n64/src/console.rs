use std::ops::Range;

use crate::{
    Accessory, Bus, Capture, Controller, ControllerPak, Cpu, Frame, RamSize, Recompiler, Rom, Rsp,
    Save, recompiler::Progress,
};

const CYCLES_PER_INSTRUCTION: u64 = 1;
const RSP_STEPS: u8 = 2;
const CPU_STEPS: u8 = 3;
const RSP_SPACE: Range<u32> = 0x0400_0000..0x0420_0000;
const X105_BOOT_COUNT: u32 = 23_437_500;

pub struct Console {
    cpu: Cpu,
    rsp: Rsp,
    bus: Bus,
    rsp_phase: u8,
    cycles: u64,
}

impl Console {
    pub fn new(rom: &Rom, ram: RamSize) -> Self {
        let mut bus = Bus::new(rom, ram);
        bus.boot(rom);
        bus.set_save(rom.header.save_type().map(Save::new));
        bus.insert_accessory(0, Some(Accessory::ControllerPak(ControllerPak::default())));
        let cpu = if rom.encrypted_boot_code() {
            Cpu::resume(bus.load_game_code(rom), X105_BOOT_COUNT)
        } else {
            Cpu::ipl3(rom.header.video_standard().tv_type(), rom.cic_seed())
        };
        Self {
            cpu,
            rsp: Rsp::default(),
            bus,
            rsp_phase: 0,
            cycles: 0,
        }
    }

    pub fn cpu(&self) -> &Cpu {
        &self.cpu
    }

    #[cfg(test)]
    pub(crate) fn cpu_mut(&mut self) -> &mut Cpu {
        &mut self.cpu
    }

    pub fn rsp(&self) -> &Rsp {
        &self.rsp
    }

    pub fn bus(&self) -> &Bus {
        &self.bus
    }

    pub fn spawn_rdp(&mut self) {
        self.bus.spawn_rdp();
    }

    pub fn stream_rdp(&mut self) -> bool {
        self.bus.stream_rdp()
    }

    pub fn take_stream(&mut self) -> Vec<u8> {
        self.bus.take_stream()
    }

    pub fn write_back(&mut self, executed: u64, start: usize, data: &[u8]) {
        self.bus.write_back(executed, start, data);
    }

    pub fn set_controller(&mut self, port: usize, controller: Option<Controller>) {
        self.bus.set_controller(port, controller);
    }

    pub fn insert_accessory(&mut self, port: usize, accessory: Option<Accessory>) {
        self.bus.insert_accessory(port, accessory);
    }

    pub fn set_save(&mut self, save: Option<Save>) {
        self.bus.set_save(save);
    }

    pub fn audio_rate(&self) -> u32 {
        self.bus.audio_rate()
    }

    pub fn drain_audio(&mut self) -> Vec<[i16; 2]> {
        self.bus.drain_audio()
    }

    #[inline]
    pub fn step(&mut self) {
        let cycles = self.step_cpu();
        for _ in 0..cycles {
            self.rsp_cycle();
        }
    }

    #[inline]
    fn step_cpu(&mut self) -> u64 {
        self.cpu.set_rcp_interrupt(self.bus.interrupt_pending());
        let cycles = CYCLES_PER_INSTRUCTION + self.cpu.step(&mut self.bus);
        self.bus.tick(cycles);
        self.cycles += cycles;
        cycles
    }

    #[inline]
    fn rsp_cycle(&mut self) {
        self.rsp_phase += RSP_STEPS;
        if self.rsp_phase >= CPU_STEPS {
            self.rsp_phase -= CPU_STEPS;
            self.rsp.step(&mut self.bus);
        }
    }

    fn advance(&mut self, limit: u64, mut recompiler: Option<&mut Recompiler>) {
        let (fields, mut resume) = (self.bus.fields(), 0);
        while self.cycles < limit && self.bus.fields() == fields {
            let compiled = self.cycles >= resume
                && recompiler
                    .as_deref_mut()
                    .is_some_and(|recompiler| self.run_compiled(recompiler, limit, &mut resume));
            if !compiled {
                self.step();
            }
            if self.cpu.spinning() {
                self.fast_forward(limit, recompiler.as_deref_mut());
            }
        }
    }

    fn run_compiled(&mut self, recompiler: &mut Recompiler, limit: u64, resume: &mut u64) -> bool {
        self.cpu.set_rcp_interrupt(self.bus.interrupt_pending());
        if !self.bus.rsp_halted() {
            return self.bus.dma_horizon() == u64::MAX && self.lead(recompiler, limit);
        }
        let used = self.run_recompiled(recompiler, limit - self.cycles, resume);
        self.rsp_phase = self.phase_after(used);
        used > 0
    }

    fn run_recompiled(
        &mut self,
        recompiler: &mut Recompiler,
        cycles: u64,
        resume: &mut u64,
    ) -> u64 {
        if !self.cpu.compilable() {
            return 0;
        }
        let budget = self
            .bus
            .cycles_to_next_event()
            .min(self.cpu.cycles_to_timer())
            .min(cycles);
        let Progress { used, starved } = recompiler.run(&mut self.cpu, &mut self.bus, budget);
        if starved {
            *resume = self.cycles + budget;
        }
        if used > 0 {
            self.cpu.advance(used);
            self.bus.tick(used);
            self.cycles += used;
        }
        used
    }

    fn lead(&mut self, recompiler: &mut Recompiler, limit: u64) -> bool {
        let budget = self
            .bus
            .cycles_to_next_event()
            .min(limit - self.cycles)
            .min(self.bus.dma_horizon());
        let steps = self.rsp_steps(budget);
        let snapshot = self.rsp.snapshot(&self.bus);
        self.bus.dmem_mut().record();
        let led = recompiler.run_rsp(&mut self.rsp, &mut self.bus, steps, true);
        let horizon = if led == steps {
            budget
        } else {
            (3 * led + 2 - u64::from(self.rsp_phase)) / 2
        };
        let (start, fields, mut resume) = (self.cycles, self.bus.fields(), 0);
        while self.cycles - start < horizon && self.bus.fields() == fields {
            self.cpu.set_rcp_interrupt(self.bus.interrupt_pending());
            let cycles = horizon - (self.cycles - start);
            if self.cycles >= resume && self.run_recompiled(recompiler, cycles, &mut resume) > 0 {
                continue;
            }
            if self.cpu.reaches(&self.bus, &RSP_SPACE) {
                break;
            }
            self.step_cpu();
            if self.cpu.spinning() {
                break;
            }
        }
        let used = self.cycles - start;
        let needed = self.rsp_steps(used);
        if needed < led {
            self.bus.dmem_mut().rewind();
            self.rsp.restore(&snapshot, &mut self.bus);
            self.rsp.run(&mut self.bus, needed);
        }
        self.bus.dmem_mut().settle();
        for _ in led..needed {
            self.rsp.step(&mut self.bus);
        }
        self.rsp_phase = self.phase_after(used);
        used > 0
    }

    fn idle_budget(&mut self, cycles: u64) -> u64 {
        self.cpu.set_rcp_interrupt(self.bus.interrupt_pending());
        if !self.cpu.idle(&self.bus) {
            return 0;
        }
        self.bus
            .cycles_to_next_event()
            .min(self.cpu.idle_cycles())
            .min(cycles)
            & !1
    }

    fn skip(&mut self, cycles: u64) {
        self.cpu.skip(cycles);
        self.bus.tick(cycles);
        self.cycles += cycles;
    }

    fn fast_forward(&mut self, limit: u64, mut recompiler: Option<&mut Recompiler>) {
        let budget = self.idle_budget(limit.saturating_sub(self.cycles));
        let interrupt = self.bus.interrupt_pending();
        let mut cycles = 0;
        while cycles < budget && self.bus.interrupt_pending() == interrupt {
            let used = if self.bus.rsp_halted() {
                self.rsp_phase = self.phase_after(budget - cycles);
                budget - cycles
            } else {
                let chunk = (budget - cycles).min(self.bus.dma_horizon());
                self.run_rsp(chunk, recompiler.as_deref_mut())
            };
            self.skip(used);
            cycles += used;
        }
    }

    fn run_rsp(&mut self, cycles: u64, recompiler: Option<&mut Recompiler>) -> u64 {
        let steps = self.rsp_steps(cycles);
        let executed = match recompiler {
            Some(recompiler) => recompiler.run_rsp(&mut self.rsp, &mut self.bus, steps, false),
            None => self.rsp.run(&mut self.bus, steps),
        };
        let used = if executed == steps {
            cycles
        } else {
            let cycle = (3 * executed - u64::from(self.rsp_phase)).div_ceil(2);
            cycle.next_multiple_of(2)
        };
        for _ in executed..self.rsp_steps(used) {
            self.rsp.step(&mut self.bus);
        }
        self.rsp_phase = self.phase_after(used);
        used
    }

    fn rsp_steps(&self, cycles: u64) -> u64 {
        (u64::from(self.rsp_phase) + cycles * u64::from(RSP_STEPS)) / u64::from(CPU_STEPS)
    }

    fn phase_after(&self, cycles: u64) -> u8 {
        ((u64::from(self.rsp_phase) + cycles * u64::from(RSP_STEPS)) % u64::from(CPU_STEPS)) as u8
    }

    #[cfg(test)]
    pub(crate) fn bus_mut(&mut self) -> &mut Bus {
        &mut self.bus
    }

    pub fn frame(&self) -> Option<Frame> {
        self.bus.frame()
    }

    pub fn capture_frame(&mut self) {
        self.bus.capture_frame();
    }

    pub fn shown_frame(&self) -> Option<&Frame> {
        self.bus.shown_frame()
    }

    pub fn poll_frame(&mut self) {
        self.bus.poll_frame();
    }

    pub fn settle_frame(&mut self) {
        self.bus.settle_frame();
    }

    pub fn field_rate(&self) -> f64 {
        self.bus.field_rate()
    }

    pub fn run_frame(&mut self) {
        self.run_frame_with(None);
    }

    pub fn run_frame_with(&mut self, recompiler: Option<&mut Recompiler>) {
        self.advance(u64::MAX, recompiler);
        self.bus.record_field();
        self.bus.stream_field();
    }

    pub fn start_recording(&mut self) -> bool {
        self.bus.start_recording()
    }

    pub fn stop_recording(&mut self) -> Option<Capture> {
        self.bus.stop_recording()
    }

    pub fn run(&mut self, cycles: u64) {
        self.run_with(cycles, None);
    }

    pub fn run_with(&mut self, cycles: u64, mut recompiler: Option<&mut Recompiler>) {
        let limit = self.cycles + cycles;
        while self.cycles < limit {
            self.advance(limit, recompiler.as_deref_mut());
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{Interface, Rom, RumblePak, SaveType, bus::tests::test_rom};

    const LOOP: u32 = 0x1000_FFFF;
    const VECTOR: u64 = 0xFFFF_FFFF_8000_0180;

    pub(crate) fn console(program: &[u32]) -> Console {
        let mut bytes = test_rom().data().to_vec();
        for (index, word) in program.iter().enumerate() {
            let offset = 0x1000 + index * 4;
            bytes[offset..offset + 4].copy_from_slice(&word.to_be_bytes());
        }
        let mut console = Console::new(&Rom::parse(&bytes).unwrap(), RamSize::Base);
        console
            .bus
            .rdram_mut()
            .view_mut(0x400..0x10_0400)
            .unwrap()
            .copy_from_slice(&bytes[0x1000..0x10_1000]);
        console.cpu = Cpu::boot(0x8000_0400);
        console.cpu.warm(0x8000_0400, program.len());
        console
    }

    #[test]
    fn streams_the_rdp_for_the_gpu() {
        let mut console = console(&[]);

        assert!(console.stream_rdp());
        console.write_back(1, 0x20_0000, &[0xAB]);
        console.run(100);
        console.run_frame();

        assert_eq!(console.bus().read_u8(0x20_0000), 0xAB);
        assert!(!console.take_stream().is_empty());
    }

    #[test]
    fn records_the_rdp_until_stopped() {
        let mut console = console(&[]);

        assert!(console.start_recording());
        let capture = console.stop_recording().unwrap();

        assert_eq!(capture.rdram.len(), RamSize::Base.bytes());
        assert_eq!(console.stop_recording(), None);
    }

    #[test]
    fn starts_the_ipl3_with_the_registers_left_by_the_pif() {
        let mut bytes = test_rom().data().to_vec();
        bytes[0x3E] = b'E';
        let mut console = Console::new(&Rom::parse(&bytes).unwrap(), RamSize::Base);
        console.spawn_rdp();

        assert_eq!(console.cpu().pc(), 0xFFFF_FFFF_A400_0040);
        assert_eq!(
            [11, 20, 22, 29].map(|index| console.cpu().gpr(index)),
            [0xFFFF_FFFF_A400_0040, 1, 0x3F, 0xFFFF_FFFF_A400_1FF0]
        );
        assert_eq!(
            console.bus().read_u32(0x0400_0040),
            u32::from_be_bytes(bytes[0x40..0x44].try_into().unwrap())
        );
    }

    #[test]
    fn boots_games_with_an_encrypted_ipl3_straight_into_their_code() {
        let mut bytes = test_rom().data().to_vec();
        crate::rom::forge_x105_boot_code(&mut bytes);
        let console = Console::new(&Rom::parse(&bytes).unwrap(), RamSize::Base);

        assert_eq!(console.cpu().pc(), 0xFFFF_FFFF_8000_0400);
        assert_eq!(
            console.bus().read_u32(0x400),
            u32::from_be_bytes(bytes[0x1000..0x1004].try_into().unwrap())
        );
    }

    #[test]
    fn moves_the_video_beam_while_running() {
        let mut console = console(&[LOOP, 0]);

        console.run(5958 * 3);

        assert_eq!(console.bus().register(Interface::Vi, 4), 6);
    }

    #[test]
    fn delivers_the_unmasked_vi_interrupt_to_the_cpu() {
        let mut console = console(&[0x3408_0401, 0x4088_6000, LOOP, 0]);
        console.bus.write_u32(0x0440_000C, 2);
        console.bus.write_u32(0x0440_0000, 2);

        console.run(5958);

        assert_eq!(console.bus().register(Interface::Mi, 2), 1 << 3);
        assert_ne!(console.cpu().pc(), VECTOR);

        console.bus.write_u32(0x0430_000C, 1 << 7);
        console.run(1);

        assert_eq!(console.cpu().pc(), VECTOR);
    }

    #[test]
    fn reports_the_controller_plugged_by_the_frontend() {
        let mut console = console(&[LOOP, 0]);
        console.set_controller(
            0,
            Some(Controller {
                buttons: Controller::Z,
                ..Controller::default()
            }),
        );
        console.bus.write_u32(0x1FC0_07C0, 0xFF01_0401);
        console.bus.write_u32(0x1FC0_07C8, 0xFE00_0000);
        console.bus.write_u32(0x1FC0_07FC, 1);

        console.bus.write_u32(0x0480_0004, 0x1FC0_07C0);

        assert_eq!(console.bus().read_u32(0x1FC0_07C4), 0x2000_0000);
    }

    #[test]
    fn exposes_paks_and_saves_to_the_frontend() {
        let mut bytes = test_rom().data().to_vec();
        bytes[0x3C..0x40].copy_from_slice(&[b'E', b'D', b'E', 0x20]);
        let mut console = Console::new(&Rom::parse(&bytes).unwrap(), RamSize::Base);
        assert_eq!(console.bus().save(), Some(&Save::new(SaveType::Eeprom16K)));

        let mut save = Save::new(SaveType::Eeprom4K);
        save.load(&[0x42; 8]);
        console.set_save(Some(save.clone()));
        console.insert_accessory(
            1,
            Some(Accessory::ControllerPak(ControllerPak::with_data(
                &[0x24; 4],
            ))),
        );
        console.insert_accessory(2, Some(Accessory::RumblePak(RumblePak::default())));

        assert_eq!(console.bus().save(), Some(&save));
        assert_eq!(
            console
                .bus()
                .accessory(1)
                .unwrap()
                .controller_pak()
                .unwrap()
                .data()[..5],
            [0x24, 0x24, 0x24, 0x24, 0]
        );
        assert_eq!(
            console.bus().accessory(0),
            Some(&Accessory::ControllerPak(ControllerPak::default()))
        );
        assert_eq!(
            console.bus().accessory(2),
            Some(&Accessory::RumblePak(RumblePak::default()))
        );
        assert_eq!(console.bus().accessory(3), None);
        assert_eq!(console.bus().accessory(9), None);
    }

    #[test]
    fn hands_the_played_audio_to_the_frontend() {
        let mut console = console(&[LOOP, 0]);
        console.bus.write_u32(0x0010_0000, 0x0102_0304);
        console.bus.write_u32(0x0450_0010, 1103);
        console.bus.write_u32(0x0450_0008, 1);
        console.bus.write_u32(0x0450_0000, 0x0010_0000);
        console.bus.write_u32(0x0450_0004, 8);

        console.run(2200);

        assert_eq!(console.audio_rate(), 44_095);
        assert_eq!(console.drain_audio(), vec![[0x0102, 0x0304]]);
    }

    #[test]
    fn runs_until_the_beam_ends_the_field() {
        let mut console = console(&[LOOP, 0]);
        console.bus.write_u32(0x0440_0018, 3);

        console.run_frame();

        assert_eq!(console.bus().fields(), 1);
        assert!(console.field_rate() > 7000.0);
        assert_eq!(console.bus().register(Interface::Vi, 4), 0);
        assert_eq!(console.cpu().pc(), 0xFFFF_FFFF_8000_0400);
    }

    #[test]
    fn shows_the_framebuffer_scanned_by_the_vi() {
        let mut console = console(&[LOOP, 0]);
        assert_eq!(console.frame(), None);
        console.bus.write_u32(0x0010_0000, 0xF801_07C1);
        console.bus.write_u32(0x0010_0004, 0x003F_FFFF);
        for (index, value) in [2, 0x0010_0000, 2, 0, 0, 0, 0, 0, 0, 2, 4, 0, 0x400, 0x400]
            .into_iter()
            .enumerate()
        {
            console.bus.write_u32(0x0440_0000 + index as u32 * 4, value);
        }

        let frame = console.frame().unwrap();

        assert_eq!((frame.width, frame.height), (2, 2));
        assert_eq!(
            frame.pixels,
            [
                0xFF, 0, 0, 0xFF, 0, 0xFF, 0, 0xFF, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF
            ]
        );
    }

    #[test]
    fn keeps_the_rsp_running_while_the_cpu_idles() {
        let mut console = console(&[LOOP, 0]);
        console.bus.write_u32(0x0400_1000, 0x3401_0007);
        console.bus.write_u32(0x0400_1004, 0x3402_0009);
        console.bus.write_u32(0x0400_1008, 0x0000_000D);
        console.bus.write_u32(0x0430_000C, 1 << 1);
        console.bus.write_u32(0x0404_0010, 0x101);

        console.run(10);

        assert_eq!(console.rsp().gpr(1), 7);
        assert_eq!(console.rsp().gpr(2), 9);
        assert_eq!(console.bus().register(Interface::Mi, 2), 1);
        assert_eq!(console.cpu().pc(), 0xFFFF_FFFF_8000_0400);
        assert_eq!(console.cycles, 10);
    }

    #[test]
    fn runs_a_busy_rsp_for_the_whole_idle_stretch() {
        let mut console = console(&[LOOP, 0]);
        console.bus.write_u32(0x0400_1000, 0x2421_0001);
        console.bus.write_u32(0x0400_1004, 0x0800_0000);
        console.bus.write_u32(0x0404_0010, 1);

        console.run(10);

        assert_eq!(console.rsp().gpr(1), 2);
        assert_eq!(console.cycles, 10);
    }

    #[test]
    fn finishes_the_cycle_pair_after_an_rsp_register_write() {
        let mut console = console(&[LOOP, 0]);
        for (index, word) in [
            0,
            0,
            0,
            0,
            0x4080_3800,
            0x3401_0007,
            0x3402_0009,
            0x0000_000D,
        ]
        .into_iter()
        .enumerate()
        {
            console.bus.write_u32(0x0400_1000 + index as u32 * 4, word);
        }
        console.bus.write_u32(0x0430_000C, 1 << 1);
        console.bus.write_u32(0x0404_0010, 0x101);

        console.run(20);

        assert_eq!(console.rsp().gpr(1), 7);
        assert_eq!(console.rsp().gpr(2), 9);
        assert_eq!(console.bus().register(Interface::Mi, 2), 1);
        assert_eq!(console.cycles, 20);
    }

    #[test]
    fn executes_a_spin_loop_that_does_work_in_its_delay_slot() {
        let mut console = console(&[LOOP, 0x2508_0001]);

        console.run(10);

        assert_eq!(console.cpu().gpr(8), 5);
        assert_eq!(console.cycles, 10);
    }

    #[test]
    fn spins_on_a_jump_to_itself_only() {
        let mut spinning = console(&[0x0800_0100, 0]);
        let mut leaving = console(&[0x0800_0102, 0]);

        spinning.step();
        leaving.step();

        assert!(spinning.cpu().spinning());
        assert!(!leaving.cpu().spinning());
    }

    #[test]
    fn runs_the_rsp_two_steps_every_three_cpu_steps() {
        let mut console = console(&[LOOP, 0]);
        console.bus.write_u32(0x0400_1000, 0x3401_0007);
        console.bus.write_u32(0x0400_1004, 0x3402_0009);
        console.bus.write_u32(0x0404_0010, 1);

        console.run(2);

        assert_eq!(console.rsp().gpr(1), 7);
        assert_eq!(console.rsp().gpr(2), 0);

        console.run(1);

        assert_eq!(console.rsp().gpr(2), 9);
    }
}
