//! Shared fixtures of the demolition tests: an occupant double with programmable answers and the
//! small services the demolition filter and the occupant queries call.
use super::*;
use av_testkit::FakePropertyHolder;

/// A foundation occupant double with a fixed usage.
pub(super) struct Foundation(pub i32);
impl Object for Foundation {}
impl FakeFoundationOccupantInterface for Foundation {
    fn get_usage(&self) -> i32 {
        self.0
    }
}

/// A network occupant double that records every flag mask it is asked about.
#[derive(Default)]
pub(super) struct Net {
    pub blocked: Cell<bool>,
    pub asked: RefCell<Vec<u32>>,
}
impl Object for Net {}
impl FakeNetworkOccupantInterface for Net {
    fn has_any_network_flag(&self, any_network_flag: u32) -> bool {
        self.asked.borrow_mut().push(any_network_flag);
        self.blocked.get()
    }
}

/// An occupant double: type, position, city cells, groups, removability, and the optional
/// foundation and network faces.
pub(super) struct Occ {
    pub ty: u32,
    pub position: Cell<[f32; 3]>,
    pub cells: Cell<GridRect<i32>>,
    pub groups: RefCell<Vec<u32>>,
    pub removable: Cell<bool>,
    pub remove_args: RefCell<Vec<i32>>,
    pub foundation: Option<Rc<Foundation>>,
    pub net: Option<Rc<Net>>,
    pub holder: Rc<FakePropertyHolder>,
}

impl Object for Occ {}
impl FakeOccupantInterface for Occ {
    fn get_type(&self) -> u32 {
        self.ty
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        *out_position = self.position.get();
    }
    fn get_bounding_city_cells(&self, out_rect: &mut GridRect<i32>) {
        *out_rect = self.cells.get();
    }
    fn is_occupant_group(&self, group: u32) -> bool {
        self.groups.borrow().contains(&group)
    }
    fn can_remove(&self, remove: i32) -> bool {
        self.remove_args.borrow_mut().push(remove);
        self.removable.get()
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
    fn as_foundation_occupant(&self) -> Option<Rc<dyn FoundationOccupantInterface>> {
        self.foundation.clone().map(|f| f as Rc<dyn FoundationOccupantInterface>)
    }
    fn as_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.net.clone().map(|n| n as Rc<dyn NetworkOccupantInterface>)
    }
}

impl Occ {
    /// An occupant of type `ty` standing on the centre of city cell (0, 0).
    pub fn new(ty: u32) -> Occ {
        Occ::at_cell(ty, 0, 0)
    }

    /// An occupant of type `ty` standing on the centre of city cell (x, z), cells being 16 m wide.
    pub fn at_cell(ty: u32, x: i32, z: i32) -> Occ {
        Occ {
            ty,
            position: Cell::new([
                f32::from(i16::try_from(x).unwrap()) * 16.0 + 8.0,
                0.0,
                f32::from(i16::try_from(z).unwrap()) * 16.0 + 8.0,
            ]),
            cells: Cell::new(GridRect { x1: x, y1: z, x2: x, y2: z }),
            groups: RefCell::default(),
            removable: Cell::new(true),
            remove_args: RefCell::default(),
            foundation: None,
            net: None,
            holder: Rc::new(FakePropertyHolder::default()),
        }
    }

    pub fn rc(self) -> Rc<Occ> {
        Rc::new(self)
    }
}

/// The occupant as the interface the filters take.
pub(super) fn dynocc(o: &Rc<Occ>) -> Rc<dyn OccupantInterface> {
    o.clone()
}

/// A 3D view double that answers a fixed view level.
pub(super) struct View(pub i32);
impl Object for View {}
impl FakeView3DWinInterface for View {
    fn get_current_view_level(&self) -> i32 {
        self.0
    }
}

/// A filter double that answers a fixed value and counts its questions.
pub(super) struct Verdict {
    pub answer: bool,
    pub asked: Cell<u32>,
}
impl Verdict {
    pub fn new(answer: bool) -> Rc<Verdict> {
        Rc::new(Verdict { answer, asked: Cell::new(0) })
    }
}
impl Object for Verdict {}
impl FakeOccupantFilterInterface for Verdict {
    fn is_occupant_included(&self, _occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.asked.set(self.asked.get() + 1);
        self.answer
    }
}

/// A lot double that hands out a fixed list of occupants.
pub(super) struct Lot(pub Vec<Rc<dyn OccupantInterface>>);
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn get_lot_occupants(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) {
        out_occupants.extend(self.0.iter().cloned());
    }
}

/// A city double whose cell corners lie on a 16 m grid.
pub(super) struct City;
impl Object for City {}
impl FakeCityInterface for City {
    fn cell_corner_to_position(&self, x: i32, z: i32, out_x: &mut f32, out_z: &mut f32) {
        *out_x = f32::from(i16::try_from(x).unwrap()) * 16.0;
        *out_z = f32::from(i16::try_from(z).unwrap()) * 16.0;
    }
}

/// A demolition manager with its filter installed (as `init` leaves it).
pub(super) fn demolition_with_filter() -> Rc<Demolition> {
    let d = Demolition::new();
    *d.filter.borrow_mut() = Some(DemolitionFilterCom::default().into_rc());
    d
}

pub(super) const UNKNOWN_TYPE: u32 = 0x1234_5678;
