use crate::{
    Accessory, Controller,
    pak::{address, crc},
};

const INFO: u8 = 0x00;
const RESET_INFO: u8 = 0xFF;
const STATE: u8 = 0x01;
const READ_PAK: u8 = 0x02;
const WRITE_PAK: u8 = 0x03;
const IDENTIFIER: [u8; 2] = [0x05, 0x00];
const PAK_PRESENT: u8 = 0x01;
const PAK_ABSENT: u8 = 0x02;
const PAK_NEW: u8 = 0x03;
const BLOCK: usize = 32;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Port {
    pub controller: Option<Controller>,
    pub pak: Option<Accessory>,
    fresh: bool,
}

impl Port {
    pub fn plugged() -> Self {
        Self {
            controller: Some(Controller::default()),
            ..Self::default()
        }
    }

    pub fn insert(&mut self, pak: Option<Accessory>) {
        self.fresh = pak.is_some();
        self.pak = pak;
    }

    pub fn respond(&mut self, request: &[u8]) -> Option<Option<Vec<u8>>> {
        let controller = self.controller?;
        Some(match *request {
            [INFO | RESET_INFO, ..] => Some(vec![IDENTIFIER[0], IDENTIFIER[1], self.status()]),
            [STATE, ..] => Some(controller.state().to_vec()),
            [READ_PAK, high, low, ..] => Some(self.read(high, low)),
            [WRITE_PAK, high, low, ref data @ ..] if data.len() >= BLOCK => {
                Some(vec![self.write(high, low, &data[..BLOCK])])
            }
            _ => None,
        })
    }

    fn status(&mut self) -> u8 {
        match (&self.pak, self.fresh) {
            (None, _) => PAK_ABSENT,
            (Some(_), true) => {
                self.fresh = false;
                PAK_NEW
            }
            (Some(_), false) => PAK_PRESENT,
        }
    }

    fn ready(&mut self, high: u8, low: u8) -> Option<(&mut Accessory, usize)> {
        if self.fresh {
            return None;
        }
        let address = address(high, low)?;
        Some((self.pak.as_mut()?, address))
    }

    fn read(&mut self, high: u8, low: u8) -> Vec<u8> {
        let (mut reply, valid) = match self.ready(high, low) {
            Some((pak, address)) => (pak.read(address).to_vec(), true),
            None => (vec![0; BLOCK], false),
        };
        let check = crc(&reply);
        reply.push(if valid { check } else { !check });
        reply
    }

    fn write(&mut self, high: u8, low: u8, data: &[u8]) -> u8 {
        match self.ready(high, low) {
            Some((pak, address)) => {
                pak.write(address, data);
                crc(data)
            }
            None => !crc(data),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ControllerPak, RumblePak};

    fn port(pak: Option<ControllerPak>) -> Port {
        let mut port = Port::plugged();
        port.insert(pak.map(Accessory::ControllerPak));
        port
    }

    fn controller_pak(port: &Port) -> &ControllerPak {
        port.pak.as_ref().unwrap().controller_pak().unwrap()
    }

    fn write_request(high: u8, low: u8, value: u8) -> Vec<u8> {
        let mut request = vec![WRITE_PAK, high, low];
        request.extend([value; BLOCK]);
        request
    }

    #[test]
    fn stays_silent_without_a_controller() {
        let mut port = Port::default();

        assert_eq!(port.respond(&[INFO]), None);
    }

    #[test]
    fn reports_the_controller_state() {
        let mut port = port(None);
        port.controller = Some(Controller {
            buttons: Controller::B,
            x: 3,
            y: 4,
        });

        assert_eq!(port.respond(&[STATE]), Some(Some(vec![0x40, 0, 3, 4])));
        assert_eq!(port.respond(&[0x07]), Some(None));
        assert_eq!(port.respond(&[]), Some(None));
        assert_eq!(port.respond(&[WRITE_PAK, 0, 0, 1]), Some(None));
    }

    #[test]
    fn answers_like_an_empty_slot_without_pak() {
        let mut port = port(None);

        assert_eq!(
            port.respond(&[RESET_INFO]),
            Some(Some(vec![0x05, 0x00, 0x02]))
        );
        let mut empty = vec![0; BLOCK];
        empty.push(0xFF);
        assert_eq!(port.respond(&[READ_PAK, 0x00, 0x00]), Some(Some(empty)));
        assert_eq!(
            port.respond(&write_request(0x00, 0x00, 0x80)),
            Some(Some(vec![!0xB8]))
        );
    }

    #[test]
    fn unlocks_a_new_pak_after_one_info() {
        let mut port = port(Some(ControllerPak::with_data(&[0x01; 0x40])));

        assert_eq!(
            port.respond(&write_request(0x00, 0x00, 0x80)),
            Some(Some(vec![!0xB8]))
        );
        assert_eq!(port.respond(&[INFO]), Some(Some(vec![0x05, 0x00, 0x03])));
        assert_eq!(port.respond(&[INFO]), Some(Some(vec![0x05, 0x00, 0x01])));

        let mut block = vec![0x01; BLOCK];
        block.push(0xEB);
        assert_eq!(port.respond(&[READ_PAK, 0x00, 0x00]), Some(Some(block)));
    }

    #[test]
    fn writes_blocks_with_a_valid_address_checksum() {
        let mut port = port(Some(ControllerPak::default()));
        port.respond(&[INFO]);

        assert_eq!(
            port.respond(&write_request(0x00, 0x35, 0x80)),
            Some(Some(vec![0xB8]))
        );
        assert_eq!(
            port.respond(&write_request(0x00, 0x34, 0x01)),
            Some(Some(vec![!0xEB]))
        );

        assert_eq!(&controller_pak(&port).data()[0x20..0x40], &[0x80; BLOCK]);
        let mut block = vec![0x80; BLOCK];
        block.push(0xB8);
        assert_eq!(port.respond(&[READ_PAK, 0x00, 0x35]), Some(Some(block)));
    }

    #[test]
    fn ignores_the_upper_half_of_a_controller_pak() {
        let mut port = port(Some(ControllerPak::default()));
        port.respond(&[INFO]);

        assert_eq!(
            port.respond(&write_request(0x80, 0x01, 0x80)),
            Some(Some(vec![0xB8]))
        );

        let mut empty = vec![0; BLOCK];
        empty.push(0x00);
        assert_eq!(port.respond(&[READ_PAK, 0x80, 0x01]), Some(Some(empty)));
        assert_eq!(controller_pak(&port), &ControllerPak::default());
    }

    #[test]
    fn spins_a_rumble_pak_through_the_joybus() {
        let mut port = Port::plugged();
        port.insert(Some(Accessory::RumblePak(RumblePak::default())));
        port.respond(&[INFO]);

        let mut probe = vec![0x80; BLOCK];
        probe.push(crc(&probe));
        assert_eq!(port.respond(&[READ_PAK, 0x80, 0x01]), Some(Some(probe)));
        port.respond(&write_request(0xC0, 0x1B, 0x01));

        assert!(port.pak.as_ref().unwrap().rumbling());
    }
}
