use retro_n64::Controller;

const STICK_RANGE: f32 = 80.0;
const C_THRESHOLD: f32 = 0.5;

const MAPPING: [(u32, u16); 12] = [
    (0, Controller::A),
    (2, Controller::B),
    (4, Controller::L),
    (5, Controller::R),
    (6, Controller::Z),
    (7, Controller::Z),
    (9, Controller::START),
    (12, Controller::UP),
    (13, Controller::DOWN),
    (14, Controller::LEFT),
    (15, Controller::RIGHT),
    (3, Controller::C_UP),
];

pub fn controller(pressed: u32, axes: [f32; 4]) -> Controller {
    let mut buttons = MAPPING
        .iter()
        .filter(|(index, _)| pressed & 1 << index != 0)
        .fold(0, |buttons, (_, button)| buttons | button);
    let [x, y, c_x, c_y] = axes;
    for (active, button) in [
        (c_y < -C_THRESHOLD, Controller::C_UP),
        (c_y > C_THRESHOLD, Controller::C_DOWN),
        (c_x < -C_THRESHOLD, Controller::C_LEFT),
        (c_x > C_THRESHOLD, Controller::C_RIGHT),
    ] {
        if active {
            buttons |= button;
        }
    }
    Controller {
        buttons,
        x: stick(x),
        y: stick(-y),
    }
}

fn stick(value: f32) -> i8 {
    (value.clamp(-1.0, 1.0) * STICK_RANGE).round() as i8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_the_standard_gamepad_buttons() {
        let pressed = 1 | 1 << 2 | 1 << 7 | 1 << 9 | 1 << 13 | 1 << 1;

        let controller = controller(pressed, [0.0; 4]);

        assert_eq!(
            controller.buttons,
            Controller::A | Controller::B | Controller::Z | Controller::START | Controller::DOWN
        );
    }

    #[test]
    fn turns_the_right_stick_into_c_buttons() {
        assert_eq!(
            controller(0, [0.0, 0.0, -0.8, 0.9]).buttons,
            Controller::C_LEFT | Controller::C_DOWN
        );
        assert_eq!(
            controller(0, [0.0, 0.0, 0.6, -0.6]).buttons,
            Controller::C_RIGHT | Controller::C_UP
        );
        assert_eq!(controller(0, [0.0, 0.0, 0.4, -0.4]).buttons, 0);
    }

    #[test]
    fn scales_the_left_stick_with_up_positive() {
        let controller = controller(0, [0.5, -2.0, 0.0, 0.0]);

        assert_eq!((controller.x, controller.y), (40, 80));
    }
}
