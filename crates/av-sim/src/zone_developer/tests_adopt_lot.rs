//! Adopting a translated lot into a giant city's lot grid.
use super::*;
use crate::lot::LotImpl;
use av_iface::world_translate::WorldTranslate;

fn developer(cells: usize) -> Rc<ZoneDeveloper> {
    let zd = ZoneDeveloper::new();
    *zd.lot_map.borrow_mut() = vec![vec![None; cells]; cells];
    zd
}

fn lot(rect: [u16; 4]) -> Rc<LotImpl> {
    let l = LotImpl::new_default();
    l.put_rect(rect);
    l
}

fn at(zd: &ZoneDeveloper, x: usize, z: usize) -> Option<Rc<dyn LotInterface>> {
    zd.lot_map.borrow()[x][z].clone()
}

/// Behaviour: a lot shifted by (256, 256) is found on every one of its cells and joins the lot list.
#[test]
fn a_translated_lot_is_found_on_all_its_cells() {
    let zd = developer(512);
    let l = lot([44, 44, 47, 47]);
    l.translate_world(256, 256);
    let dynlot: Rc<dyn LotInterface> = l.clone();
    zd.adopt_lot(dynlot.clone()).unwrap();
    for x in 300..=303 {
        for z in 300..=303 {
            assert!(Rc::ptr_eq(&at(&zd, x, z).expect("a lot"), &dynlot), "({x}, {z})");
        }
    }
    assert!(at(&zd, 299, 300).is_none() && at(&zd, 304, 303).is_none() && at(&zd, 44, 44).is_none());
    assert_eq!(zd.lots.count.get(), 1);
    assert_eq!(zd.lots.items.borrow().len(), 1);
    assert!(Rc::ptr_eq(&zd.lots.items.borrow().iter().next().unwrap().1.0, &dynlot));
}

/// Behaviour: a lot that touches a cell of another lot is refused and leaves the grid and the list as they were.
#[test]
fn an_overlapping_lot_is_rejected() {
    let zd = developer(512);
    zd.adopt_lot(lot([300, 300, 303, 303])).unwrap();
    assert_eq!(zd.adopt_lot(lot([303, 303, 305, 305])), Err(AdoptLotError::Overlap));
    assert_eq!(zd.adopt_lot(lot([300, 300, 303, 303])), Err(AdoptLotError::Overlap), "the same cells again");
    assert!(at(&zd, 304, 304).is_none() && at(&zd, 305, 305).is_none());
    assert_eq!(zd.lots.count.get(), 1);
    // A lot next to it is fine.
    zd.adopt_lot(lot([304, 300, 305, 301])).unwrap();
    assert_eq!(zd.lots.count.get(), 2);
}

/// Behaviour: a lot must lie inside [0, cell count) in both directions.
#[test]
fn a_lot_outside_the_grid_is_rejected() {
    let zd = developer(512);
    assert_eq!(zd.adopt_lot(lot([510, 10, 512, 12])), Err(AdoptLotError::OutOfBounds));
    assert_eq!(zd.adopt_lot(lot([10, 510, 12, 512])), Err(AdoptLotError::OutOfBounds));
    assert_eq!(zd.adopt_lot(lot([5, 5, 4, 6])), Err(AdoptLotError::OutOfBounds), "inverted");
    zd.adopt_lot(lot([508, 508, 511, 511])).unwrap();
    zd.adopt_lot(lot([0, 0, 1, 1])).unwrap();
    assert_eq!(zd.lots.count.get(), 2);
    assert_eq!(ZoneDeveloper::new().adopt_lot(lot([0, 0, 0, 0])), Err(AdoptLotError::OutOfBounds), "no grid yet");
}
