use super::super::Modes;
use super::*;

const STEP: Position = [0x10, 0x20, 0];
const START: Position = [0x1000, 0x2000, 0];
const HERE: Position = [0x100, 0x200, 0];

fn rdp(modes: u64, min_level: i32) -> Rdp {
    Rdp {
        modes: Modes(modes),
        min_level,
        ..Rdp::default()
    }
}

fn level(tile: u32, magnify: bool, distant: bool, fraction: i32) -> Level {
    Level {
        tile,
        magnify,
        distant,
        fraction,
    }
}

fn signals(length: i32, end: bool, before_end: bool, next: bool) -> Signals {
    Signals {
        end,
        before_end,
        next,
        ..Signals::new(length)
    }
}

#[test]
fn classifies_span_lengths_and_shifts_end_signals() {
    let mut signals = Signals::new(8);
    assert!(signals.long && !signals.middle && !signals.short);
    assert!(Signals::new(7).middle);
    assert!(Signals::new(6).short);

    signals.at(2, 3);
    assert!(!signals.end && signals.before_end);
    signals.shift(1, 3);
    assert!(signals.end && !signals.next && signals.before_end);
    signals.shift(2, 3);
    assert!(signals.end && signals.next && !signals.before_end);
}

#[test]
fn extracts_and_offsets_texture_positions() {
    let values = [0, 0, 0, 0, 0, 1, 2, i32::MAX];

    assert_eq!(texture(&values), [1, 2, i32::MAX]);
    assert_eq!(offset([1, 2, i32::MAX], [1, 1, 1], 2), [3, 4, i32::MIN + 1]);
}

#[test]
fn measures_the_largest_coordinate_delta() {
    assert_eq!(lod((0, 0), &[(0x40, 0x10)]), Some(0x40));
    assert_eq!(lod((0, 0), &[(0x10, 0x1_FFC0)]), Some(0x3F));
    assert_eq!(lod((0, 0), &[(0x10, 0), (0x20, 0)]), Some(0x20));
    assert_eq!(lod((0, 0), &[(0x8000, 0)]), Some(0x4000));
    assert_eq!(lod((0, 0), &[(0x2_0000, 0)]), None);
    assert_eq!(lod((0, 0x4_0000), &[(0, 0)]), None);
}

#[test]
fn picks_current_level_positions_along_the_span() {
    let ahead = offset(HERE, STEP, 1);

    assert_eq!(
        current_positions(HERE, STEP, None, &signals(8, true, false, false)),
        (ahead, offset(HERE, STEP, 2))
    );
    assert_eq!(
        current_positions(HERE, STEP, Some(START), &signals(8, true, false, false)),
        (START, offset(START, STEP, 1))
    );
    assert_eq!(
        current_positions(HERE, STEP, Some(START), &signals(8, false, true, false)),
        (ahead, offset(HERE, STEP, -1))
    );
    assert_eq!(
        current_positions(HERE, STEP, Some(START), &signals(7, true, false, false)),
        (ahead, offset(HERE, STEP, -1))
    );
    assert_eq!(
        current_positions(HERE, STEP, Some(START), &signals(3, false, false, false)),
        (ahead, offset(HERE, STEP, 2))
    );
}

#[test]
fn picks_next_level_positions_across_spans() {
    let ahead = offset(HERE, STEP, 1);

    assert_eq!(
        next_positions(HERE, STEP, Some(START), &signals(8, false, false, true)),
        (offset(START, STEP, 1), offset(START, STEP, 2))
    );
    assert_eq!(
        next_positions(HERE, STEP, Some(START), &signals(7, false, false, true)),
        (START, offset(START, STEP, 1))
    );
    assert_eq!(
        next_positions(HERE, STEP, Some(START), &signals(6, false, false, true)),
        (ahead, offset(HERE, STEP, -1))
    );
    assert_eq!(
        next_positions(HERE, STEP, Some(START), &signals(3, false, false, true)),
        (ahead, offset(HERE, STEP, 2))
    );
    assert_eq!(
        next_positions(HERE, STEP, None, &signals(8, false, false, true)),
        (ahead, offset(HERE, STEP, 2))
    );
}

#[test]
fn computes_magnified_levels() {
    let plain = rdp(0, 0);

    assert_eq!(plain.level(Some(4), 0), level(0, true, true, 0xFF));
    assert_eq!(plain.level(Some(4), 2), level(0, true, false, 0));
    assert_eq!(
        rdp(1 << 49, 4).level(Some(2), 2),
        level(0, true, false, 0x120)
    );
    assert_eq!(
        rdp(1 << 50, 4).level(Some(10), 2),
        level(0, true, false, 0x50)
    );
}

#[test]
fn computes_minified_levels() {
    let plain = rdp(0, 0);
    let detailed = rdp(1 << 50, 0);

    assert_eq!(plain.level(Some(0x120), 0), level(3, false, true, 0xFF));
    assert_eq!(plain.level(Some(0x120), 5), level(3, false, false, 0x20));
    assert_eq!(plain.level(Some(0x120), 3), level(3, false, true, 0xFF));
    assert_eq!(plain.level(Some(0x2000), 5), level(0, false, true, 0xFF));
    assert_eq!(detailed.level(Some(0x2000), 5), level(0, false, true, 0));
    assert_eq!(plain.level(Some(0x4000), 5), level(0, false, true, 0xFF));
    assert_eq!(plain.level(None, 5), level(0, false, true, 0xFF));
}

#[test]
fn selects_level_tiles() {
    let plain = rdp(1 << 48, 0);
    let detailed = rdp(1 << 50, 0);
    let sharpened = rdp(1 << 49, 0);
    let near = level(1, false, false, 0);
    let close = level(0, true, false, 0);
    let far = level(1, false, true, 0);

    assert!(plain.levels_enabled());
    assert!(!detailed.levels_enabled());
    assert_eq!(plain.level_tile(2, near, 3), 3);
    assert_eq!(plain.level_tile(2, far, 3), 5);
    assert_eq!(detailed.level_tile(7, near, 3), 1);
    assert_eq!(detailed.level_tile(2, close, 3), 2);
    assert_eq!(plain.level_tiles(2, near, 3), (3, 4));
    assert_eq!(plain.level_tiles(2, far, 3), (5, 5));
    assert_eq!(plain.level_tiles(2, close, 3), (2, 2));
    assert_eq!(sharpened.level_tiles(2, close, 3), (2, 3));
    assert_eq!(detailed.level_tiles(2, near, 3), (4, 5));
    assert_eq!(detailed.level_tiles(2, close, 3), (2, 3));
    assert_eq!(detailed.level_tiles(2, far, 3), (6, 6));
}
