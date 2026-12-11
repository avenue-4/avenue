//! City corners on a city that is not square.
use crate::view_utilities::ViewUtilities;

/// At every rotation the four corners are the city's four corners, each once: a 640 x 384-cell city is 10240 m wide
/// and 6144 m deep. Corner 2 at rotation 1 took the width for its depth, which put the camera's scroll bound past the
/// end of a wide city and short of the far corner of a deep one.
#[test]
fn corners_cover_the_whole_rectangle_at_every_rotation() {
    for (w, h) in [(10240.0f32, 6144.0f32), (6144.0, 10240.0), (4096.0, 4096.0)] {
        let mut vu = ViewUtilities::new();
        vu.city_width = w;
        vu.city_depth = h;
        for rotation in 0..4 {
            vu.rotation = rotation;
            let mut seen: Vec<(f32, f32)> = (0..4)
                .map(|corner| {
                    let mut out = [f32::NAN; 3];
                    vu.get_city_corner_position(corner, &mut out);
                    assert_eq!(out[1], 0.0);
                    (out[0], out[2])
                })
                .collect();
            seen.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
            assert_eq!(seen, vec![(0.0, 0.0), (0.0, h), (w, 0.0), (w, h)], "{w} x {h}, rotation {rotation}");
        }
    }
}
