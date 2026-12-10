use crate::{Bus, Controller, ControllerPak, Cpu, Frame, RamSize, Rom, Rsp, Save};

const CYCLES_PER_INSTRUCTION: u64 = 1;
const RSP_STEPS: u8 = 2;
const CPU_STEPS: u8 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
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
        let entry = bus.boot(&rom.header);
        bus.set_save(rom.header.save_type().map(Save::new));
        Self {
            cpu: Cpu::boot(entry),
            rsp: Rsp::default(),
            bus,
            rsp_phase: 0,
            cycles: 0,
        }
    }

    pub fn cpu(&self) -> &Cpu {
        &self.cpu
    }

    pub fn rsp(&self) -> &Rsp {
        &self.rsp
    }

    pub fn bus(&self) -> &Bus {
        &self.bus
    }

    pub fn set_controller(&mut self, port: usize, controller: Option<Controller>) {
        self.bus.set_controller(port, controller);
    }

    pub fn insert_pak(&mut self, port: usize, pak: Option<ControllerPak>) {
        self.bus.insert_pak(port, pak);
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
        self.cpu.set_rcp_interrupt(self.bus.interrupt_pending());
        self.cpu.step(&mut self.bus);
        self.bus.tick(CYCLES_PER_INSTRUCTION);
        self.cycles += CYCLES_PER_INSTRUCTION;
        self.rsp_cycle();
    }

    #[inline]
    fn rsp_cycle(&mut self) {
        self.rsp_phase += RSP_STEPS;
        if self.rsp_phase >= CPU_STEPS {
            self.rsp_phase -= CPU_STEPS;
            self.rsp.step(&mut self.bus);
        }
    }

    fn advance(&mut self, limit: u64) {
        let fields = self.bus.fields();
        while self.cycles < limit && self.bus.fields() == fields {
            self.step();
            if self.cpu.spinning() {
                self.fast_forward(limit);
            }
        }
    }

    fn fast_forward(&mut self, limit: u64) {
        self.cpu.set_rcp_interrupt(self.bus.interrupt_pending());
        if !self.cpu.idle(&self.bus) {
            return;
        }
        let budget = self
            .bus
            .cycles_to_next_event()
            .min(self.cpu.idle_cycles())
            .min(limit.saturating_sub(self.cycles))
            & !1;
        let interrupt = self.bus.interrupt_pending();
        let mut cycles = 0;
        while cycles < budget && self.bus.interrupt_pending() == interrupt {
            if self.bus.rsp_halted() {
                self.rsp_phase = self.phase_after(budget - cycles);
                cycles = budget;
            } else {
                cycles += self.run_rsp(budget - cycles);
            }
        }
        self.cpu.skip(cycles);
        self.bus.tick(cycles);
        self.cycles += cycles;
    }

    fn run_rsp(&mut self, cycles: u64) -> u64 {
        let steps = self.rsp_steps(cycles);
        let executed = self.rsp.run(&mut self.bus, steps);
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

    pub fn frame(&self) -> Option<Frame> {
        self.bus.frame()
    }

    pub fn field_rate(&self) -> f64 {
        self.bus.field_rate()
    }

    pub fn run_frame(&mut self) {
        self.advance(u64::MAX);
    }

    pub fn run(&mut self, cycles: u64) {
        let limit = self.cycles + cycles;
        while self.cycles < limit {
            self.advance(limit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Interface, Rom, SaveType, bus::tests::test_rom};

    const LOOP: u32 = 0x1000_FFFF;
    const VECTOR: u64 = 0xFFFF_FFFF_8000_0180;

    fn console(program: &[u32]) -> Console {
        let mut bytes = test_rom().data().to_vec();
        for (index, word) in program.iter().enumerate() {
            let offset = 0x1000 + index * 4;
            bytes[offset..offset + 4].copy_from_slice(&word.to_be_bytes());
        }
        Console::new(&Rom::parse(&bytes).unwrap(), RamSize::Base)
    }

    #[test]
    fn boots_the_cartridge_at_its_entry_point() {
        let console = console(&[LOOP, 0]);

        assert_eq!(console.cpu().pc(), 0xFFFF_FFFF_8000_0400);
        assert_eq!(console.bus().read_u32(0x400), LOOP);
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
        console.insert_pak(1, Some(ControllerPak::with_data(&[0x24; 4])));

        assert_eq!(console.bus().save(), Some(&save));
        assert_eq!(
            console.bus().pak(1).unwrap().data()[..5],
            [0x24, 0x24, 0x24, 0x24, 0]
        );
        assert_eq!(console.bus().pak(0), None);
        assert_eq!(console.bus().pak(9), None);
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
