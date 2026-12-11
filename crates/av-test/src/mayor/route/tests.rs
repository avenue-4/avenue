use super::*;
use crate::mayor::mind::Mind;

fn land(m: &Mind) -> Router<'_> {
    Router {
        mind: m,
        turn: 30,
        min_step: 10,
        step: Box::new(|m: &Mind, _a, b: (i32, i32)| if m.cell(b.0, b.1).water { None } else { Some(10) }),
    }
}

/// A straight corridor is one drag; a detour around water is a few straight drags.
#[test]
fn routes_are_straight_runs_around_water() {
    let mut m = Mind::flat(30, 20, 10.0);
    let r = land(&m).find(&[(2, 10)], &|x, z| (x, z) == (27, 10), 10_000).unwrap();
    assert_eq!(straight_runs(&r), vec![((2, 10), (27, 10))]);
    for z in 0..16 {
        m.cell_mut(15, z).water = true;
    }
    let r = land(&m).find(&[(2, 10)], &|x, z| (x, z) == (27, 10), 10_000).unwrap();
    assert!(r.iter().all(|&(x, z)| !m.cell(x, z).water));
    let runs = straight_runs(&r);
    assert!(runs.len() <= 3, "around the end of the water in at most three drags: {runs:?}");
    assert_eq!(run_cells((3, 4), (3, 1)), vec![(3, 4), (3, 3), (3, 2), (3, 1)]);
}

#[test]
fn no_route_across_a_full_river() {
    let mut m = Mind::flat(30, 20, 10.0);
    for z in 0..20 {
        m.cell_mut(15, z).water = true;
    }
    assert!(land(&m).find(&[(2, 10)], &|x, _| x == 27, 10_000).is_none());
}
