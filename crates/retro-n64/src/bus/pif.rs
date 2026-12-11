use super::port::Port;
use crate::{Accessory, Controller, Save};

pub const RAM_SIZE: usize = 0x40;

const COMMAND: usize = RAM_SIZE - 1;
const CONFIGURE: u8 = 0x01;
const CHALLENGE: u8 = 0x02;
const CHALLENGE_START: usize = 0x30;
const CHALLENGE_NIBBLES: usize = 30;
const TERMINATE_BOOT: u8 = 0x08;
const CHANNELS: usize = 5;
const PORTS: usize = 4;
const LENGTH: u8 = 0x3F;
const SKIP: u8 = 0x80;
const RESET: u8 = 0x40;
const NO_DEVICE: u8 = 0x80;
const TIMEOUT: u8 = 0x40;
const NEXT_CHANNEL: u8 = 0x00;
const RESET_CHANNEL: u8 = 0xFD;
const END: u8 = 0xFE;
const NOP: u8 = 0xFF;
const JOYBUS_BASE: u64 = 13_600;
const CONTROLLER_COMMAND: u64 = 22_000;
const EMPTY_PORT_COMMAND: u64 = 18_000;
const ACCESSORY_COMMAND: u64 = 20_000;
const SHORT_COMMAND: u64 = 1_420;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pif {
    pub ram: [u8; RAM_SIZE],
    configured: bool,
    booted: bool,
    ports: [Port; PORTS],
}

impl Default for Pif {
    fn default() -> Self {
        Self {
            ram: [0; RAM_SIZE],
            configured: false,
            booted: false,
            ports: [
                Port::plugged(),
                Port::default(),
                Port::default(),
                Port::default(),
            ],
        }
    }
}

impl Pif {
    pub fn set_controller(&mut self, port: usize, controller: Option<Controller>) {
        if let Some(slot) = self.ports.get_mut(port) {
            slot.controller = controller;
        }
    }

    pub fn insert_accessory(&mut self, port: usize, pak: Option<Accessory>) {
        if let Some(slot) = self.ports.get_mut(port) {
            slot.insert(pak);
        }
    }

    pub fn accessory(&self, port: usize) -> Option<&Accessory> {
        self.ports.get(port)?.pak.as_ref()
    }

    pub fn written(&mut self, offset: usize, length: usize) {
        if offset + length <= COMMAND {
            return;
        }
        let command = self.ram[COMMAND];
        self.configured |= command & CONFIGURE != 0;
        self.ram[COMMAND] &= !CONFIGURE;
        if !self.booted && command & TERMINATE_BOOT != 0 {
            self.booted = true;
            self.ram[COMMAND] &= !TERMINATE_BOOT;
        }
    }

    pub fn joybus_cycles(&self) -> u64 {
        let (mut clocks, mut index, mut channel) = (JOYBUS_BASE, 0, 0);
        while index < RAM_SIZE && channel < CHANNELS {
            match self.ram[index] {
                END => {
                    clocks += SHORT_COMMAND;
                    break;
                }
                NOP => {
                    clocks += SHORT_COMMAND;
                    index += 1;
                }
                NEXT_CHANNEL | RESET_CHANNEL => {
                    clocks += SHORT_COMMAND;
                    channel += 1;
                    index += 1;
                }
                transmit => {
                    let receive = self.ram.get(index + 1).map_or(0, |&byte| byte & LENGTH);
                    index += 2 + usize::from(transmit & LENGTH) + usize::from(receive);
                    clocks += match self.ports.get(channel) {
                        Some(port) if port.controller.is_some() => CONTROLLER_COMMAND,
                        Some(_) => EMPTY_PORT_COMMAND,
                        None => ACCESSORY_COMMAND,
                    };
                    channel += 1;
                }
            }
        }
        clocks * 3 / 2
    }

    pub fn execute(&mut self, mut save: Option<&mut Save>) {
        if self.ram[COMMAND] & CHALLENGE != 0 {
            self.challenge();
            return;
        }
        if !self.configured {
            return;
        }
        let mut channel = 0;
        let mut index = 0;
        while index < COMMAND && channel < CHANNELS {
            match self.ram[index] {
                END => break,
                NOP | RESET_CHANNEL => index += 1,
                NEXT_CHANNEL => {
                    channel += 1;
                    index += 1;
                }
                transmit => {
                    let header = index + 1;
                    let send = header + 1;
                    let receive = send + usize::from(transmit & LENGTH);
                    let end = receive + usize::from(self.ram[header] & LENGTH);
                    if end > COMMAND {
                        break;
                    }
                    if transmit & (SKIP | RESET) == 0 {
                        let request = self.ram[send..receive].to_vec();
                        let response = self.device(channel, &request, save.as_deref_mut());
                        self.ram[header] |= reply(&mut self.ram[receive..end], response);
                    }
                    index = end;
                    channel += 1;
                }
            }
        }
    }

    fn device(
        &mut self,
        channel: usize,
        request: &[u8],
        save: Option<&mut Save>,
    ) -> Option<Option<Vec<u8>>> {
        match self.ports.get_mut(channel) {
            Some(port) => port.respond(request),
            None => {
                let save = save.filter(|save| save.kind().eeprom())?;
                Some(save.respond(request))
            }
        }
    }
}

impl Pif {
    fn challenge(&mut self) {
        let area = &mut self.ram[CHALLENGE_START..COMMAND];
        let mut nibbles = [0; CHALLENGE_NIBBLES];
        for (pair, byte) in nibbles.as_chunks_mut::<2>().0.iter_mut().zip(area.iter()) {
            *pair = [byte >> 4, byte & 0xF];
        }
        respond(&mut nibbles);
        for (byte, pair) in area.iter_mut().zip(nibbles.as_chunks::<2>().0) {
            *byte = (pair[0] << 4) | pair[1];
        }
        self.ram[COMMAND] &= !CHALLENGE;
    }
}

fn respond(nibbles: &mut [u8]) {
    let (mut key, mut carry) = (5_u8, true);
    for nibble in nibbles {
        if *nibble & 1 == 0 {
            key += 8;
        }
        if key & 2 == 0 {
            key += 4;
        }
        let mixed = (key + *nibble) & 0xF;
        key = if carry { mixed } else { mixed + 7 };
        let sum = ((key + mixed) & 0xF) + mixed + u8::from(carry);
        carry = sum >= 0x10;
        key = !sum & 0xF;
        *nibble = key;
    }
}

fn reply(area: &mut [u8], response: Option<Option<Vec<u8>>>) -> u8 {
    match response {
        None => NO_DEVICE,
        Some(None) => TIMEOUT,
        Some(Some(bytes)) => {
            let count = bytes.len().min(area.len());
            area[..count].copy_from_slice(&bytes[..count]);
            if count < area.len() { TIMEOUT } else { 0 }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ControllerPak, RumblePak, SaveType};

    fn configured(frame: &[u8]) -> Pif {
        let mut pif = Pif::default();
        pif.ram[..frame.len()].copy_from_slice(frame);
        pif.ram[COMMAND] = CONFIGURE;
        pif.written(0, RAM_SIZE);
        pif
    }

    #[test]
    fn reads_the_first_controller_on_each_execution() {
        let mut pif = configured(&[0xFF, 0x01, 0x04, 0x01, 0, 0, 0, 0, 0xFE]);
        assert_eq!(pif.ram[COMMAND], 0);

        pif.set_controller(
            0,
            Some(Controller {
                buttons: Controller::A,
                x: 5,
                y: -5,
            }),
        );
        pif.execute(None);
        assert_eq!(
            &pif.ram[..9],
            &[0xFF, 0x01, 0x04, 0x01, 0x80, 0x00, 5, 0xFB, 0xFE]
        );

        pif.set_controller(0, Some(Controller::default()));
        pif.execute(None);
        assert_eq!(&pif.ram[4..8], &[0, 0, 0, 0]);
    }

    #[test]
    fn walks_the_five_channels_and_flags_missing_devices() {
        let mut pif = configured(&[
            0x01, 0x03, 0x00, 0, 0, 0, 0x01, 0x03, 0x00, 0, 0, 0, 0x00, 0x00, 0x01, 0x03, 0x00, 0,
            0, 0, 0x01, 0x03, 0x00, 0, 0, 0, 0xFE,
        ]);
        pif.set_controller(1, Some(Controller::default()));
        pif.set_controller(4, Some(Controller::default()));

        pif.execute(None);

        assert_eq!(&pif.ram[..6], &[0x01, 0x03, 0x00, 0x05, 0x00, 0x02]);
        assert_eq!(&pif.ram[6..12], &[0x01, 0x03, 0x00, 0x05, 0x00, 0x02]);
        assert_eq!(pif.ram[15], 0x83);
        assert_eq!(pif.ram[21], 0x03);
    }

    #[test]
    fn flags_timeouts_for_short_or_unknown_replies() {
        let mut pif = configured(&[0x01, 0x05, 0x00, 0, 0, 0, 0, 0, 0xFE]);

        pif.execute(None);

        assert_eq!(&pif.ram[..8], &[0x01, 0x45, 0x00, 0x05, 0x00, 0x02, 0, 0]);

        let mut pif = configured(&[0x01, 0x01, 0x07, 0x00, 0xFE]);
        pif.execute(None);
        assert_eq!(&pif.ram[..5], &[0x01, 0x41, 0x07, 0x00, 0xFE]);
    }

    #[test]
    fn truncates_replies_longer_than_requested() {
        let mut pif = configured(&[0x01, 0x02, 0x01, 0, 0, 0xFE]);

        pif.execute(None);

        assert_eq!(&pif.ram[..6], &[0x01, 0x02, 0x01, 0, 0, 0xFE]);
    }

    #[test]
    fn skips_and_resets_channels_without_replying() {
        let mut pif = configured(&[0x81, 0x03, 0x00, 7, 7, 7, 0x41, 0x03, 0x00, 7, 7, 7, 0xFD]);
        pif.set_controller(1, Some(Controller::default()));

        pif.execute(None);

        assert_eq!(
            &pif.ram[..12],
            &[0x81, 0x03, 0x00, 7, 7, 7, 0x41, 0x03, 0x00, 7, 7, 7]
        );
    }

    #[test]
    fn stops_at_frames_overflowing_the_command_byte() {
        let mut frame = [0xFF; COMMAND];
        frame[60] = 0x01;
        frame[61] = 0x04;
        let mut pif = configured(&frame);
        pif.execute(None);
        assert_eq!(&pif.ram[60..COMMAND], &[0x01, 0x04, 0xFF]);

        let mut frame = [0xFF; COMMAND];
        frame[62] = 0x01;
        let mut pif = configured(&frame);
        pif.execute(None);
        assert_eq!(pif.ram[62], 0x01);
    }

    #[test]
    fn waits_for_a_configured_frame_then_keeps_running_it() {
        let mut pif = Pif::default();
        pif.ram[..7].copy_from_slice(&[0x01, 0x03, 0x00, 0, 0, 0, 0xFE]);
        pif.ram[COMMAND] = 0x04;
        pif.written(0x3C, 4);
        pif.execute(None);
        assert_eq!(&pif.ram[3..6], &[0, 0, 0]);

        pif.ram[COMMAND] = CONFIGURE;
        pif.written(0, RAM_SIZE);
        pif.written(0, RAM_SIZE);
        pif.execute(None);
        assert_eq!(&pif.ram[3..6], &[0x05, 0x00, 0x02]);

        pif.ram[0x10] = 0xAA;
        pif.written(0x10, 4);
        assert_eq!(pif.ram[COMMAND], 0);
    }

    #[test]
    fn times_the_joybus_by_the_devices_it_talks_to() {
        let mut pif = Pif::default();
        let frame = [
            NOP,
            0x01,
            0x04,
            0x01,
            0,
            0,
            0,
            0,
            0x01,
            0x04,
            0x01,
            0,
            0,
            0,
            0,
            NEXT_CHANNEL,
            RESET_CHANNEL,
            0x02,
            0x08,
            0x04,
            0x00,
        ];
        pif.ram[..frame.len()].copy_from_slice(&frame);

        assert_eq!(
            pif.joybus_cycles(),
            (13_600 + 1_420 + 22_000 + 18_000 + 2 * 1_420 + 20_000) * 3 / 2
        );

        pif.ram[0] = END;
        assert_eq!(pif.joybus_cycles(), (13_600 + 1_420) * 3 / 2);

        pif.ram = [NOP; RAM_SIZE];
        pif.ram[COMMAND] = 0x01;
        assert_eq!(pif.joybus_cycles(), (13_600 + 63 * 1_420 + 22_000) * 3 / 2);
    }

    #[test]
    fn answers_the_cic_challenge_in_place() {
        let mut pif = Pif::default();
        pif.ram[CHALLENGE_START..COMMAND].copy_from_slice(&[
            0x8B, 0x00, 0x62, 0x00, 0x18, 0x00, 0x06, 0x00, 0x01, 0x00, 0xC0, 0x00, 0xB0, 0x00,
            0x00,
        ]);
        pif.ram[COMMAND] = CHALLENGE;
        pif.written(0, RAM_SIZE);

        pif.execute(None);

        assert_eq!(
            &pif.ram[CHALLENGE_START..],
            &[
                0x3E, 0xC6, 0xC0, 0x4E, 0xBD, 0x37, 0x15, 0x55, 0x5A, 0x8C, 0x2A, 0x8C, 0xD3, 0x71,
                0x71, 0x00,
            ]
        );
    }

    #[test]
    fn terminates_the_boot_once() {
        let mut pif = Pif::default();
        pif.ram[COMMAND] = TERMINATE_BOOT;
        pif.written(0x3C, 4);
        assert_eq!(pif.ram[COMMAND], 0);

        pif.ram[COMMAND] = TERMINATE_BOOT | CONFIGURE;
        pif.written(0x3C, 4);
        assert_eq!(pif.ram[COMMAND], TERMINATE_BOOT);
    }

    #[test]
    fn talks_to_the_cartridge_eeprom_on_the_fifth_channel() {
        let mut pif = configured(&[
            0, 0, 0, 0, 0x02, 0x08, 0x04, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0xFE,
        ]);
        let mut save = Save::new(SaveType::Eeprom4K);
        save.load(&[1, 2, 3, 4, 5, 6, 7, 8]);

        pif.execute(Some(&mut save));
        assert_eq!(&pif.ram[8..16], &[1, 2, 3, 4, 5, 6, 7, 8]);

        pif.ram[5] = 0x08;
        pif.execute(Some(&mut Save::new(SaveType::Sram32K)));
        assert_eq!(pif.ram[5], 0x88);
    }

    #[test]
    fn keeps_a_controller_pak_per_port() {
        let mut pif = Pif::default();

        pif.insert_accessory(2, Some(Accessory::ControllerPak(ControllerPak::default())));

        assert_eq!(
            pif.accessory(2),
            Some(&Accessory::ControllerPak(ControllerPak::default()))
        );
        assert_eq!(pif.accessory(0), None);
    }

    #[test]
    fn ignores_ports_beyond_the_fourth() {
        let mut pif = Pif::default();

        pif.set_controller(7, None);
        pif.insert_accessory(7, Some(Accessory::RumblePak(RumblePak::default())));

        assert_eq!(pif, Pif::default());
    }
}
