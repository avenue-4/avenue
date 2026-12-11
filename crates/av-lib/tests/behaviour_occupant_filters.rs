//! Behaviour tests of the occupant filters: which occupants each filter class lets through when the occupant manager, the view, the demolition tool or the prop manager iterate the city with it. Through the test facade only (docs/CONTRACT-TESTS.md); the inventory is tests/BEHAVIOURS.md.

use std::cell::Cell;
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{FakeCity, FakeOccupant, FakeValue, World};

const CLSID_OCCUPANT_FILTER: u32 = 0xa9c7_4dc9;
const CLSID_DEFAULT_FILTER: u32 = 0xc9c7_5eae;
const CLSID_TYPE_FILTER: u32 = 0xe9c7_5ed1;
const CLSID_TYPES_FILTER: u32 = 0xe9c7_5ee8;
const CLSID_TYPES_FILTER_HASHED: u32 = 0xaa25_cb90;
const CLSID_REALISTIC_FILTER: u32 = 0x8a7a_1c2c;
const CLSID_NETWORK_FILTER: u32 = 0xeac3_a3d2;
const CLSID_VIEW_LEVEL_FILTER: u32 = 0xaac3_c01d;
const CLSID_STRING_FILTER: u32 = 0x0bce_b6c2;
const CLSID_LOT_BASE_TEXTURE: u32 = 0xc97f_987c;

/// The IID the underground occupant answers from its query interface: 1242607554.
const IID_UNDERGROUND_OCCUPANT: u32 = 0x4a10_afc2;
/// The subway occupant's own CLSID, which its query interface answers.
const IID_SUBWAY_OCCUPANT: u32 = 0xca16_374f;
/// The pipe occupant's own CLSID, which its query interface answers.
const IID_PIPE_OCCUPANT: u32 = 0x49c0_5b9f;

const TYPE_PROP: u32 = 0xa823_821e;
const TYPE_FLORA: u32 = 0x7475_8926;
const TYPE_NETWORK: u32 = 0xc772_bf98;

fn world() -> World {
    World::builder().classes(av_lib::CLASSES).build()
}

fn filter(w: &World, clsid: u32) -> Rc<dyn OccupantFilterInterface> {
    w.create::<dyn OccupantFilterInterface>(clsid).expect("GZCOM_Create of the filter")
}

fn included(f: &dyn OccupantFilterInterface, o: &Rc<dyn OccupantInterface>) -> bool {
    f.is_occupant_included(Some(o))
}

fn plain(ty: u32) -> Rc<FakeOccupant> {
    FakeOccupant::at_cell(ty, 2, 3)
}

/// An underground occupant (pipe or subway) as the game's class answers the interface lookup
/// (UndergroundOccupantCom: a hand-written the interface lookup whose IIDs are not the object's
/// own plain faces): OccupantInterface, Object, 0x4a10afc2 and its class CLSID.
struct Underground {
    base: Rc<FakeOccupant>,
    clsid: u32,
}
impl Underground {
    fn new(clsid: u32) -> Rc<Underground> {
        Rc::new(Underground { base: plain(TYPE_NETWORK), clsid })
    }
}
/// The underground side of [`Underground`]: the filters only test that there is one.
struct UndergroundPart;
impl av_iface::UndergroundOccupant for UndergroundPart {
    fn get_hidden_triangles(&self, _: &mut bool, _: &mut bool, _: &mut bool) {
        unreachable!("the filters call nothing on the underground side")
    }
    fn model_state_changed(&self, _: bool) {
        unreachable!("the filters call nothing on the underground side")
    }
    fn get_cell(&self, _: &mut i32, _: &mut i32) {
        unreachable!("the filters call nothing on the underground side")
    }
    fn slot_108(&self, _: bool) {
        unreachable!("the filters call nothing on the underground side")
    }
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        unreachable!("the filters call nothing on the underground side")
    }
    fn get_query_data(&self, _: &mut u32, _: &mut i32, _: &mut [f32; 4], _: &mut f32) {
        unreachable!("the filters call nothing on the underground side")
    }
}

impl Object for Underground {
    // Test double of an occupant class whose interface lookup is written by hand (the shape of
    // av_networks' UndergroundOccupantCom).
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        let me = std::rc::Rc::clone(&self);
        if iid == IID_UNDERGROUND_OCCUPANT
            || iid == self.clsid
            || iid == <dyn OccupantInterface as framework::object::InterfaceId>::IID
        {
            return Some(framework::answer!(dyn OccupantInterface, me));
        }
        if iid == 1 {
            return Some(framework::answer!(dyn Object, me));
        }
        None
    }
}
impl FakeOccupantInterface for Underground {
    fn get_type(&self) -> u32 {
        self.base.ty
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.base.holder.clone())
    }
    fn is_occupant_group(&self, group: u32) -> bool {
        self.base.groups.borrow().contains(&group)
    }
    fn as_underground_occupant(&self) -> Option<Rc<dyn av_iface::UndergroundOccupant>> {
        Some(Rc::new(UndergroundPart))
    }
    fn underground_piece_kind(&self) -> Option<av_iface::UndergroundPieceKind> {
        Some(if self.clsid == IID_SUBWAY_OCCUPANT {
            av_iface::UndergroundPieceKind::Subway
        } else {
            av_iface::UndergroundPieceKind::Pipe
        })
    }
}

/// A network occupant with a network flag word (`GetNetworkFlag`).
struct Network {
    me: std::rc::Weak<Network>,
    flags: Cell<u32>,
}
impl Object for Network {
    framework::interfaces! { Network { dyn OccupantInterface, dyn NetworkOccupantInterface, dyn Object } }
}
impl FakeOccupantInterface for Network {
    fn as_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn NetworkOccupantInterface>)
    }
}
impl FakeNetworkOccupantInterface for Network {
    fn get_network_flag(&self) -> u32 {
        self.flags.get()
    }
}

/// A lot whose habitation state the realistic filter reads (`GetState`).
struct Lot(u32);
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn get_state(&self) -> Lot_HabitationState {
        Lot_HabitationState(self.0)
    }
}

/// A lot manager with one lot on every cell, recording the cells asked.
struct Lots {
    lot: Rc<Lot>,
    asked: std::cell::RefCell<Vec<(i32, i32, bool)>>,
}
impl Object for Lots {}
impl FakeLotManager for Lots {
    fn get_lot(&self, x: i32, z: i32, include_pending: bool) -> Option<Rc<dyn LotInterface>> {
        self.asked.borrow_mut().push((x, z, include_pending));
        Some(self.lot.clone())
    }
}

/// Every filter class answers the serializable, unknown and [`OccupantFilterInterface`] interfaces, and its own class ID (`GetCLSID`).
#[test]
fn each_filter_class_answers_its_faces_and_class_id() {
    let w = world();
    for clsid in [
        CLSID_OCCUPANT_FILTER,
        CLSID_DEFAULT_FILTER,
        CLSID_TYPE_FILTER,
        CLSID_TYPES_FILTER,
        CLSID_TYPES_FILTER_HASHED,
        CLSID_REALISTIC_FILTER,
        CLSID_NETWORK_FILTER,
        CLSID_VIEW_LEVEL_FILTER,
        CLSID_STRING_FILTER,
    ] {
        let f = filter(&w, clsid);
        let s = f.role::<dyn Serializable>().unwrap_or_else(|| panic!("{clsid:#x}: cIGZSerializable"));
        assert_eq!(s.get_gzclsid(), clsid);
        assert!(f.role::<dyn Object>().is_some());
        assert!(f.role::<dyn OccupantInterface>().is_none());
    }
}

/// The base filter asks `IsOccupantTypeIncluded` of the occupant's type, which is true; the type filter wants its one type (the type field is 0 when created). The vector filter includes everything while empty; the hashed one includes nothing while empty (`find`).
#[test]
fn type_filters_include_by_occupant_type() {
    let w = world();
    let prop = plain(TYPE_PROP).occupant();
    assert!(included(&*filter(&w, CLSID_OCCUPANT_FILTER), &prop));
    let t = filter(&w, CLSID_TYPE_FILTER);
    assert!(!included(&*t, &prop));
    assert!(t.is_occupant_type_included(0), "a new type filter wants type 0");
    assert!(included(&*filter(&w, CLSID_TYPES_FILTER), &prop), "empty vector: every type");
    let hashed = filter(&w, CLSID_TYPES_FILTER_HASHED);
    assert!(!included(&*hashed, &prop), "empty set: no type");
}

/// The default filter leaves out an occupant that answers IID 0x4a10afc2 (an underground occupant: pipes, subways), one of the groups 16919 / 16904 / 16925, and, through its property-holder check, one with property 0x49512a09 or 0x8a15f1bd, or the bool 0xcaa45670 set to true. A plain prop passes.
#[test]
fn the_default_filter_leaves_out_underground_and_hidden_occupants() {
    let w = world();
    let f = filter(&w, CLSID_DEFAULT_FILTER);
    assert!(included(&*f, &plain(TYPE_PROP).occupant()));
    let pipe: Rc<dyn OccupantInterface> = Underground::new(IID_PIPE_OCCUPANT);
    assert!(!included(&*f, &pipe), "InterfaceLookup(0x4a10afc2) answers: an underground occupant");
    for g in [16919, 16904, 16925] {
        assert!(!included(&*f, &plain(TYPE_PROP).in_groups(&[g]).occupant()), "group {g}");
    }
    assert!(!included(&*f, &plain(TYPE_PROP).with(0x4951_2a09, FakeValue::Uint32(0)).occupant()));
    assert!(!included(&*f, &plain(TYPE_PROP).with(0x8a15_f1bd, FakeValue::Uint32(0)).occupant()));
    assert!(!included(&*f, &plain(TYPE_PROP).with(0xcaa4_5670, FakeValue::Bool(true)).occupant()));
    assert!(included(&*f, &plain(TYPE_PROP).with(0xcaa4_5670, FakeValue::Bool(false)).occupant()));
}

/// After the default filter, the realistic filter leaves out an occupant of type 0x497f6d9d that answers IID 0x097f6d98 (the lot base texture occupant) when the lot on the cell of its position (found via the city's position-to-cell conversion and the lot manager's `GetLot(x, z, false)`) is in state 1; group 0x5001 is left out while the filter's flag is false.
#[test]
fn the_realistic_filter_hides_lot_textures_of_lots_in_state_1() {
    let lots = Rc::new(Lots { lot: Rc::new(Lot(1)), asked: std::cell::RefCell::default() });
    let w =
        World::builder().classes(av_lib::CLASSES).bus().city(FakeCity::new().rc()).lot_manager(lots.clone()).build();
    let f = filter(&w, CLSID_REALISTIC_FILTER);
    let tex = w.create::<dyn OccupantInterface>(CLSID_LOT_BASE_TEXTURE).expect("cSC4LotBaseTextureOccupant");
    assert!(!included(&*f, &tex), "the lot at its cell is in state 1");
    assert_eq!(*lots.asked.borrow(), vec![(0, 0, false)], "the cell of the box centre (0, 0)");

    let lots2 = Rc::new(Lots { lot: Rc::new(Lot(2)), asked: std::cell::RefCell::default() });
    let w2 = World::builder().classes(av_lib::CLASSES).bus().city(FakeCity::new().rc()).lot_manager(lots2).build();
    let f2 = filter(&w2, CLSID_REALISTIC_FILTER);
    let tex2 = w2.create::<dyn OccupantInterface>(CLSID_LOT_BASE_TEXTURE).unwrap();
    assert!(included(&*f2, &tex2), "a lot in state 2 shows its texture");
    assert!(!included(&*f2, &plain(TYPE_FLORA).in_groups(&[0x5001]).occupant()), "group 0x5001 while +0x15 is false");
}

/// The network filter includes only an occupant that answers IID 0xa821ef94 (the network occupant) and whose `GetNetworkFlag` meets the mask 0x1fff, the mask the filter is created with; anything else is left out.
#[test]
fn the_network_filter_wants_a_network_flag_in_its_mask() {
    let w = world();
    let f = filter(&w, CLSID_NETWORK_FILTER);
    let road: Rc<Network> = Rc::new_cyclic(|me| Network { me: me.clone(), flags: Cell::new(0x0004) });
    let r: Rc<dyn OccupantInterface> = road.clone();
    assert!(included(&*f, &r));
    road.flags.set(0x2000);
    assert!(!included(&*f, &r), "a flag outside 0x1fff");
    assert!(!included(&*f, &plain(TYPE_PROP).occupant()), "not a network occupant");
}

/// The view level of an occupant as given by the view-level filter (level 1 when created): a subway occupant (answers IID 0xca16374f) is level 2, a pipe (0x49c05b9f) level 3, an occupant in group 16919 level 2; a plain occupant level 1.
#[test]
fn the_view_level_filter_sorts_surface_subway_and_pipes() {
    let w = world();
    let surface = filter(&w, CLSID_VIEW_LEVEL_FILTER);
    let subway: Rc<dyn OccupantInterface> = Underground::new(IID_SUBWAY_OCCUPANT);
    let pipe: Rc<dyn OccupantInterface> = Underground::new(IID_PIPE_OCCUPANT);
    assert!(included(&*surface, &plain(TYPE_PROP).occupant()));
    assert!(!included(&*surface, &subway), "a subway is view level 2");
    assert!(!included(&*surface, &pipe), "a pipe is view level 3");
    assert!(!included(&*surface, &plain(TYPE_PROP).in_groups(&[16919]).occupant()));

    // The levels through the string filter's view-level list (SubwayLevel = 2, PlumbingLevel = 3).
    let spec = w.create::<dyn OccupantFilterInterface>(CLSID_STRING_FILTER).unwrap();
    let subway_view = spec_filter(&w, "SubwayLevel");
    let plumbing_view = spec_filter(&w, "PlumbingLevel");
    assert!(included(&*subway_view, &subway) && !included(&*subway_view, &pipe));
    assert!(included(&*plumbing_view, &pipe) && !included(&*plumbing_view, &subway));
    assert!(included(&*spec, &pipe), "the empty specification includes everything");
}

/// A string-specification filter, created without the serializable interface: the filter parses the string itself, reached here through its version-1 read, which keeps the specification. A fresh filter is made per spec.
fn spec_filter(_w: &World, spec: &str) -> Rc<dyn OccupantFilterInterface> {
    let f = av_lib::occupant_filter::StringSpecificationOccupantFilter::new();
    f.build_specification_str(&framework::EngineString::from_str(spec));
    f.into_rc()
}

/// The string-specification filter includes an occupant only if every list it has matches: "Prop" puts type 0xa823821e in the type list (names are tested from the start of each word, ignoring case).
#[test]
fn the_string_filter_matches_types_by_name() {
    let w = world();
    let props = spec_filter(&w, "prop");
    assert!(included(&*props, &plain(TYPE_PROP).occupant()));
    assert!(!included(&*props, &plain(TYPE_FLORA).occupant()));
    let both = spec_filter(&w, "Prop Flora");
    assert!(included(&*both, &plain(TYPE_FLORA).occupant()));
}
