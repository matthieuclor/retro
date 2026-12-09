use super::*;

fn span(left: i32, right: i32, minor: i32, major: i32) -> Span {
    Span {
        left,
        right,
        minor: [minor; 4],
        major: [major; 4],
        ..Span::default()
    }
}

#[test]
fn covers_whole_pixels_between_the_edges() {
    let masks = masks(&span(1, 2, 8, 24), false);

    assert_eq!(masks[..4], [0, 0xFF, 0xFF, 0]);
}

#[test]
fn covers_the_right_half_of_a_pixel_split_by_the_left_edge() {
    let masks = masks(&span(1, 2, 12, 24), false);

    assert_eq!(masks[..4], [0, 0x33, 0xFF, 0]);
}

#[test]
fn intersects_both_edges_inside_a_single_pixel() {
    let mut span = span(1, 1, 14, 12);
    span.invalid[3] = true;

    assert_eq!(masks(&span, true)[..3], [0, 0x22, 0]);
}

#[test]
fn leaves_crossed_and_empty_spans_uncovered() {
    assert_eq!(masks(&span(1, 1, 16, 8), false)[1], 0);
    assert!(
        masks(&span(2, 1, 8, 24), false)
            .iter()
            .all(|mask| *mask == 0)
    );
}

#[test]
fn decodes_the_coverage_mask() {
    assert_eq!(decode(0), Coverage::default());
    assert_eq!(
        decode(0xFF),
        Coverage {
            count: 8,
            center: true,
            offset_x: 0,
            offset_y: 0,
        }
    );
    assert_eq!(
        decode(0x05),
        Coverage {
            count: 2,
            center: false,
            offset_x: 1,
            offset_y: 3,
        }
    );
}
