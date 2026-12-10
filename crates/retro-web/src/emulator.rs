use retro_n64::{Console, Frame, RamSize, Rom};

use crate::input::controller;

const PORTS: usize = 4;
const SAMPLE_SCALE: f32 = 32768.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Status {
    Running = 0,
    Empty = 1,
    Halted = 2,
}

#[derive(Debug, Default)]
pub struct Emulator {
    rom: Vec<u8>,
    console: Option<Console>,
    halted: Option<u64>,
    frame: Option<Frame>,
    audio: Vec<f32>,
}

impl Emulator {
    pub fn rom_buffer(&mut self, length: usize) -> &mut [u8] {
        self.rom.clear();
        self.rom.resize(length, 0);
        &mut self.rom
    }

    pub fn load(&mut self) -> bool {
        self.halted = None;
        self.frame = None;
        self.audio.clear();
        self.console = Rom::parse(&self.rom)
            .ok()
            .map(|rom| Console::new(&rom, RamSize::Expanded));
        self.rom = Vec::new();
        self.console.is_some()
    }

    pub fn set_input(&mut self, port: usize, pressed: u32, axes: [f32; 4]) {
        if let Some(console) = self.console.as_mut()
            && port < PORTS
        {
            console.set_controller(port, Some(controller(pressed, axes)));
        }
    }

    pub fn run_frame(&mut self) -> Status {
        let Some(console) = self.console.as_mut() else {
            return Status::Empty;
        };
        if self.halted.is_some() {
            return Status::Halted;
        }
        let result = console.run_frame();
        self.frame = console.frame();
        let played = console.drain_audio();
        self.audio.clear();
        self.audio
            .extend(played.iter().map(|[left, _]| sample(*left)));
        self.audio
            .extend(played.iter().map(|[_, right]| sample(*right)));
        match result {
            Ok(()) => Status::Running,
            Err(stop) => {
                self.halted = Some(stop.pc);
                Status::Halted
            }
        }
    }

    pub fn halted_at(&self) -> Option<u64> {
        self.halted
    }

    pub fn frame(&self) -> Option<&Frame> {
        self.frame.as_ref()
    }

    pub fn audio(&self) -> &[f32] {
        &self.audio
    }

    pub fn audio_rate(&self) -> u32 {
        self.console.as_ref().map_or(0, Console::audio_rate)
    }
}

fn sample(value: i16) -> f32 {
    f32::from(value) / SAMPLE_SCALE
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOP: u32 = 0x1000_FFFF;

    fn rom(program: &[u32]) -> Vec<u8> {
        let mut bytes = vec![0; 0x10_1000 + program.len() * 4];
        bytes[..4].copy_from_slice(&[0x80, 0x37, 0x12, 0x40]);
        bytes[0x08..0x0C].copy_from_slice(&0x8000_0400_u32.to_be_bytes());
        for (index, word) in program.iter().enumerate() {
            let offset = 0x1000 + index * 4;
            bytes[offset..offset + 4].copy_from_slice(&word.to_be_bytes());
        }
        bytes
    }

    fn loaded(program: &[u32]) -> Emulator {
        let bytes = rom(program);
        let mut emulator = Emulator::default();
        emulator.rom_buffer(bytes.len()).copy_from_slice(&bytes);
        assert!(emulator.load());
        emulator
    }

    #[test]
    fn waits_for_a_valid_rom() {
        let mut emulator = Emulator::default();
        emulator.set_input(0, 1, [0.0; 4]);

        assert_eq!(emulator.run_frame(), Status::Empty);
        assert_eq!(emulator.audio_rate(), 0);

        emulator.rom_buffer(8).fill(0x42);

        assert!(!emulator.load());
        assert_eq!(emulator.run_frame(), Status::Empty);
    }

    #[test]
    fn shows_the_frame_and_audio_of_each_field() {
        let program = [
            0x3C08_A440,
            0x3409_0003,
            0xAD09_0000,
            0xAD09_0018,
            0x3409_0001,
            0xAD09_0024,
            0x3409_0002,
            0xAD09_0028,
            0x3409_0400,
            0xAD09_0030,
            0xAD09_0034,
            0x3C08_A450,
            0x3409_0008,
            0xAD09_0010,
            0x3409_0001,
            0xAD09_0008,
            0x3C09_0010,
            0xAD09_0000,
            0x3409_0008,
            0xAD09_0004,
            LOOP,
            0,
        ];
        let mut emulator = loaded(&program);
        emulator.set_input(0, 1, [0.0; 4]);
        emulator.set_input(7, 1, [0.0; 4]);

        assert_eq!(emulator.run_frame(), Status::Running);

        let frame = emulator.frame().unwrap();
        assert_eq!((frame.width, frame.height), (1, 1));
        assert_eq!(emulator.audio_rate(), 48_681_818 / 9);
        assert_eq!(emulator.audio(), [0.0; 4]);
        assert_eq!(emulator.halted_at(), None);
    }

    #[test]
    fn halts_on_an_unimplemented_instruction() {
        let mut emulator = loaded(&[0x4200_0002]);

        assert_eq!(emulator.run_frame(), Status::Halted);
        assert_eq!(emulator.run_frame(), Status::Halted);
        assert_eq!(emulator.halted_at(), Some(0xFFFF_FFFF_8000_0400));
        assert_eq!(emulator.frame(), None);
    }

    #[test]
    fn converts_samples_to_unit_floats() {
        assert_eq!(sample(i16::MIN), -1.0);
        assert_eq!(sample(16384), 0.5);
    }
}
