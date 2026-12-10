#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Controller {
    pub buttons: u16,
    pub x: i8,
    pub y: i8,
}

impl Controller {
    pub const A: u16 = 0x8000;
    pub const B: u16 = 0x4000;
    pub const Z: u16 = 0x2000;
    pub const START: u16 = 0x1000;
    pub const UP: u16 = 0x0800;
    pub const DOWN: u16 = 0x0400;
    pub const LEFT: u16 = 0x0200;
    pub const RIGHT: u16 = 0x0100;
    pub const L: u16 = 0x0020;
    pub const R: u16 = 0x0010;
    pub const C_UP: u16 = 0x0008;
    pub const C_DOWN: u16 = 0x0004;
    pub const C_LEFT: u16 = 0x0002;
    pub const C_RIGHT: u16 = 0x0001;

    const RESET: u16 = 0x0080;
    const RESERVED: u16 = 0x0040;
    const COMBINATION: u16 = Self::L | Self::R | Self::START;
    const IDENTIFIER: [u8; 2] = [0x05, 0x00];
    const NO_PAK: u8 = 0x02;

    pub(crate) fn respond(&self, request: &[u8]) -> Option<Vec<u8>> {
        match request.first()? {
            0x00 | 0xFF => Some(vec![Self::IDENTIFIER[0], Self::IDENTIFIER[1], Self::NO_PAK]),
            0x01 => Some(self.state().to_vec()),
            _ => None,
        }
    }

    fn state(&self) -> [u8; 4] {
        let reset = self.buttons & Self::COMBINATION == Self::COMBINATION;
        let (buttons, x, y) = if reset {
            (
                (self.buttons & !(Self::START | Self::RESERVED)) | Self::RESET,
                0,
                0,
            )
        } else {
            (
                self.buttons & !(Self::RESET | Self::RESERVED),
                self.x,
                self.y,
            )
        };
        let [high, low] = buttons.to_be_bytes();
        [high, low, x as u8, y as u8]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_itself_as_a_controller_without_pak() {
        let controller = Controller::default();

        assert_eq!(controller.respond(&[0x00]), Some(vec![0x05, 0x00, 0x02]));
        assert_eq!(controller.respond(&[0xFF]), Some(vec![0x05, 0x00, 0x02]));
    }

    #[test]
    fn reports_buttons_and_the_signed_stick_position() {
        let controller = Controller {
            buttons: Controller::A | Controller::DOWN | Controller::C_LEFT | 0xC0,
            x: -128,
            y: 127,
        };

        assert_eq!(
            controller.respond(&[0x01]),
            Some(vec![0x84, 0x02, 0x80, 0x7F])
        );
    }

    #[test]
    fn reports_a_reset_when_l_r_and_start_are_held() {
        let controller = Controller {
            buttons: Controller::L | Controller::R | Controller::START | Controller::B,
            x: 40,
            y: -40,
        };

        assert_eq!(controller.respond(&[0x01]), Some(vec![0x40, 0xB0, 0, 0]));
    }

    #[test]
    fn ignores_unsupported_and_empty_requests() {
        let controller = Controller::default();

        assert_eq!(controller.respond(&[0x02, 0x00, 0x00]), None);
        assert_eq!(controller.respond(&[]), None);
    }
}
