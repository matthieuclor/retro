use retro_n64::{Accessory, Console, ControllerPak, Frame, RamSize, Recompiler, Rom, RumblePak};

use crate::{input::controller, resampler::Resampler};

const PORTS: usize = 4;
const SAMPLE_SCALE: f32 = 32768.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Status {
    Running = 0,
    Empty = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum AccessoryKind {
    None = 0,
    ControllerPak = 1,
    RumblePak = 2,
}

impl AccessoryKind {
    pub fn from_code(code: u32) -> Self {
        match code {
            1 => Self::ControllerPak,
            2 => Self::RumblePak,
            _ => Self::None,
        }
    }
}

#[derive(Default)]
pub struct Emulator {
    rom: Vec<u8>,
    transfer: Vec<u8>,
    game: u64,
    console: Option<Console>,
    recompiler: Option<Recompiler>,
    audio: Vec<f32>,
    resampler: Resampler,
    output_rate: u32,
    gpu: bool,
    stream: Vec<u8>,
}

impl Emulator {
    pub fn rom_buffer(&mut self, length: usize) -> &mut [u8] {
        self.rom.clear();
        self.rom.resize(length, 0);
        &mut self.rom
    }

    pub fn load(&mut self) -> bool {
        self.audio.clear();
        self.resampler = Resampler::default();
        self.console = Rom::parse(&self.rom).ok().map(|rom| {
            self.game = rom.header.check_code;
            let mut console = Console::new(&rom, RamSize::Expanded);
            if !(self.gpu && console.stream_rdp()) {
                console.spawn_rdp();
            }
            console
        });
        self.recompiler = recompiler();
        self.rom = Vec::new();
        self.console.is_some()
    }

    pub fn set_gpu(&mut self, enabled: bool) {
        self.gpu = enabled;
    }

    pub fn stream(&self) -> &[u8] {
        &self.stream
    }

    pub fn write_back(&mut self, executed: u64, start: usize) {
        let bytes = std::mem::take(&mut self.transfer);
        if let Some(console) = self.console.as_mut() {
            console.write_back(executed, start, &bytes);
        }
    }

    pub fn game(&self) -> u64 {
        self.game
    }

    pub fn transfer_buffer(&mut self, length: usize) -> &mut [u8] {
        self.transfer.clear();
        self.transfer.resize(length, 0);
        &mut self.transfer
    }

    pub fn save(&self) -> &[u8] {
        self.console
            .as_ref()
            .and_then(|console| console.bus().save())
            .map_or(&[], |save| save.data())
    }

    pub fn load_save(&mut self) {
        let bytes = std::mem::take(&mut self.transfer);
        if let Some(console) = self.console.as_mut()
            && let Some(mut save) = console.bus().save().cloned()
        {
            save.load(&bytes);
            console.set_save(Some(save));
        }
    }

    pub fn pak(&self, port: usize) -> &[u8] {
        self.console
            .as_ref()
            .and_then(|console| console.bus().accessory(port))
            .and_then(Accessory::controller_pak)
            .map_or(&[], ControllerPak::data)
    }

    pub fn set_accessory(&mut self, port: usize, kind: AccessoryKind) {
        let bytes = std::mem::take(&mut self.transfer);
        let accessory = match kind {
            AccessoryKind::None => None,
            AccessoryKind::ControllerPak if bytes.is_empty() => {
                Some(Accessory::ControllerPak(ControllerPak::default()))
            }
            AccessoryKind::ControllerPak => {
                Some(Accessory::ControllerPak(ControllerPak::with_data(&bytes)))
            }
            AccessoryKind::RumblePak => Some(Accessory::RumblePak(RumblePak::default())),
        };
        if let Some(console) = self.console.as_mut()
            && port < PORTS
        {
            console.insert_accessory(port, accessory);
        }
    }

    pub fn rumbling(&self, port: usize) -> bool {
        self.console
            .as_ref()
            .and_then(|console| console.bus().accessory(port))
            .is_some_and(Accessory::rumbling)
    }

    pub fn set_output_rate(&mut self, rate: u32) {
        self.output_rate = rate;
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
        console.run_frame_with(self.recompiler.as_mut());
        self.stream = console.take_stream();
        if !self.gpu {
            console.capture_frame();
        }
        let played: Vec<[f32; 2]> = console
            .drain_audio()
            .into_iter()
            .map(|frame| frame.map(sample))
            .collect();
        self.audio.clear();
        self.resampler.resample(
            &played,
            console.audio_rate(),
            self.output_rate,
            &mut self.audio,
        );
        Status::Running
    }

    pub fn frame(&self) -> Option<&Frame> {
        self.console.as_ref().and_then(Console::shown_frame)
    }

    pub fn poll_frame(&mut self) {
        if let Some(console) = self.console.as_mut() {
            console.poll_frame();
        }
    }

    pub fn settle_frame(&mut self) {
        if let Some(console) = self.console.as_mut() {
            console.settle_frame();
        }
    }

    pub fn audio(&self) -> &[f32] {
        &self.audio
    }

    pub fn field_rate(&self) -> f64 {
        self.console.as_ref().map_or(0.0, Console::field_rate)
    }
}

#[cfg(target_arch = "wasm32")]
fn recompiler() -> Option<Recompiler> {
    Some(Recompiler::new(Box::new(crate::jit::Browser)))
}

#[cfg(not(target_arch = "wasm32"))]
fn recompiler() -> Option<Recompiler> {
    None
}

fn sample(value: i16) -> f32 {
    f32::from(value) / SAMPLE_SCALE
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOP: u32 = 0x1000_FFFF;
    const IPL3: [u32; 4] = [0x3C09_B000, 0x3529_1000, 0x0120_0008, 0];

    fn rom(program: &[u32]) -> Vec<u8> {
        let mut bytes = vec![0; 0x10_1000 + program.len() * 4];
        bytes[..4].copy_from_slice(&[0x80, 0x37, 0x12, 0x40]);
        bytes[0x08..0x0C].copy_from_slice(&0x8000_0400_u32.to_be_bytes());
        for (start, code) in [(0x40, &IPL3[..]), (0x1000, program)] {
            for (index, word) in code.iter().enumerate() {
                let offset = start + index * 4;
                bytes[offset..offset + 4].copy_from_slice(&word.to_be_bytes());
            }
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
        emulator.poll_frame();
        emulator.settle_frame();
        assert_eq!(emulator.frame(), None);
        assert_eq!(emulator.field_rate(), 0.0);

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
        emulator.set_output_rate(48_681_818 / 9);
        emulator.set_input(0, 1, [0.0; 4]);
        emulator.set_input(7, 1, [0.0; 4]);

        assert_eq!(emulator.run_frame(), Status::Running);
        emulator.poll_frame();
        emulator.settle_frame();

        let frame = emulator.frame().unwrap();
        assert_eq!((frame.width, frame.height), (1, 1));
        assert_eq!(emulator.audio(), [0.0; 4]);
        assert!(emulator.field_rate() > 0.0);
    }

    #[test]
    fn streams_the_rdp_to_the_gpu_when_asked() {
        let mut emulator = Emulator::default();
        emulator.write_back(1, 0);
        emulator.set_gpu(true);
        let bytes = rom(&[LOOP, 0]);
        emulator.rom_buffer(bytes.len()).copy_from_slice(&bytes);
        assert!(emulator.load());

        emulator.transfer_buffer(1)[0] = 0xAB;
        emulator.write_back(1, 0x70_0000);
        assert_eq!(emulator.run_frame(), Status::Running);

        assert!(!emulator.stream().is_empty());
        assert_eq!(emulator.frame(), None);
        let console = emulator.console.as_ref().unwrap();
        assert_eq!(console.bus().read_u8(0x70_0000), 0xAB);
    }

    #[test]
    fn keeps_saves_and_accessories_for_the_frontend() {
        let mut bytes = rom(&[LOOP, 0]);
        bytes[0x10..0x18].copy_from_slice(&0x0123_4567_89AB_CDEF_u64.to_be_bytes());
        bytes[0x3C..0x40].copy_from_slice(&[b'E', b'D', b'E', 0x20]);
        let mut emulator = Emulator::default();
        assert_eq!(emulator.save(), &[] as &[u8]);
        assert_eq!(emulator.pak(0), &[] as &[u8]);
        assert!(!emulator.rumbling(0));
        emulator.transfer_buffer(4).fill(1);
        emulator.load_save();
        emulator.set_accessory(0, AccessoryKind::RumblePak);
        emulator.rom_buffer(bytes.len()).copy_from_slice(&bytes);
        assert!(emulator.load());

        assert_eq!(emulator.game(), 0x0123_4567_89AB_CDEF);
        assert_eq!(emulator.save().len(), 0x800);
        assert_eq!(emulator.pak(0).len(), 0x8000);
        emulator.transfer_buffer(2).copy_from_slice(&[7, 8]);
        emulator.load_save();
        assert_eq!(emulator.save()[..3], [7, 8, 0xFF]);

        emulator.transfer_buffer(1).fill(9);
        emulator.set_accessory(1, AccessoryKind::ControllerPak);
        assert_eq!(emulator.pak(1)[..2], [9, 0]);
        emulator.set_accessory(2, AccessoryKind::ControllerPak);
        assert_eq!(emulator.pak(2)[0x20..0x3A], emulator.pak(0)[0x20..0x3A]);
        emulator.set_accessory(0, AccessoryKind::RumblePak);
        assert_eq!(emulator.pak(0), &[] as &[u8]);
        assert!(!emulator.rumbling(0));
        emulator.set_accessory(1, AccessoryKind::None);
        assert_eq!(emulator.pak(1), &[] as &[u8]);
        emulator.set_accessory(9, AccessoryKind::RumblePak);
        assert!(!emulator.rumbling(9));
    }

    #[test]
    fn decodes_accessory_codes_from_the_page() {
        assert_eq!(AccessoryKind::from_code(0), AccessoryKind::None);
        assert_eq!(AccessoryKind::from_code(1), AccessoryKind::ControllerPak);
        assert_eq!(AccessoryKind::from_code(2), AccessoryKind::RumblePak);
        assert_eq!(AccessoryKind::from_code(7), AccessoryKind::None);
    }

    #[test]
    fn converts_samples_to_unit_floats() {
        assert_eq!(sample(i16::MIN), -1.0);
        assert_eq!(sample(16384), 0.5);
    }
}
