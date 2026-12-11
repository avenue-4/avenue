//! Runs each effect cheat command against generated fakes of `SL::spView3D`, `SL::spTerrainMap`, `SL::spOccupantManager` and the prop visual effect.
use super::*;
thread_local! {
    /// The object the test's COM class 0x2977aa49 hands out (a class factory is a `fn`).
    static PROP: RefCell<Option<Rc<StubProp>>> = const { RefCell::new(None) };
    /// Calls the stubs below received, one line each.
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}
fn make_prop() -> Rc<dyn Object> {
    PROP.with(|p| p.borrow().clone()).expect("the test sets PROP") as Rc<dyn Object>
}

fn record(line: String) {
    LOG.with(|l| l.borrow_mut().push(line));
}

/// Everything the stubs recorded since the last call, one call per line.
fn log_take() -> String {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut())).join("\n")
}

struct StubView;
impl Object for StubView {}
impl FakeView3DWinInterface for StubView {
    fn set_error_report_string(&self, s: &str) {
        record(format!("view.SetErrorReportString({s})"));
    }
}

/// A terrain map whose altitude is always 10.0.
struct StubTerrainMap;
impl Object for StubTerrainMap {}
impl FakeTerrainMapInterface for StubTerrainMap {
    fn get_altitude(&self, x: f32, z: f32) -> f32 {
        record(format!("tm.GetAltitude({x},{z})"));
        10.0
    }
}

struct StubOccupantManager;
impl Object for StubOccupantManager {}
impl FakeOccupantManagerInterface for StubOccupantManager {
    fn insert_occupant(&self, _occupant: Option<&Rc<dyn OccupantInterface>>, _flags: u32) -> bool {
        record("om.InsertOccupant()".to_string());
        true
    }
}

struct StubOccupant;
impl Object for StubOccupant {}
impl FakeOccupantInterface for StubOccupant {
    fn set_position(&self, p: &[f32; 3]) {
        record(format!("occ.SetPosition({p:?})"));
    }
}

struct StubProp {
    occupant: Rc<dyn OccupantInterface>,
}
impl Object for StubProp {
    framework::interfaces! { StubProp { dyn PropOccupantVisualEffectInterface, dyn Object } }
}
impl FakePropOccupantVisualEffectInterface for StubProp {
    fn set_effect_type_name(&self, name: &str) -> bool {
        record(format!("prop.SetEffectType({name})"));
        true
    }
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        record("prop.AsOccupant()".to_string());
        Some(self.occupant.clone())
    }
    fn start_effect(&self, on: bool) -> bool {
        record(format!("prop.StartEffect(0x{:x})", u8::from(on)));
        true
    }
}

/// A visual effect that only records `Stop`.
struct StubOldEffect;
impl Object for StubOldEffect {}
impl FakeVisualEffectInterface for StubOldEffect {
    fn stop(&self, t: VisualEffectTransitionType) {
        record(format!("old.Stop(0x{:x})", t.0));
    }
}

fn cmd(words: &[&str]) -> CmdLine {
    CmdLine::new(words.iter().map(std::string::ToString::to_string).collect())
}

/// Installs the SL stubs; the terrain map's altitude answers 10.0 and the log starts empty.
fn install() {
    ctx().set_view3d(Some(Rc::new(StubView) as Rc<dyn View3DWinInterface>));
    ctx().set_terrain_map(Some(Rc::new(StubTerrainMap) as Rc<dyn TerrainMapInterface>));
    ctx().set_occupant_manager(Some(Rc::new(StubOccupantManager) as Rc<dyn OccupantManagerInterface>));
    let _ = log_take();
}

fn uninstall() {
    ctx().set_view3d(None);
    ctx().set_terrain_map(None);
    ctx().set_occupant_manager(None);
}

#[test]
fn kill_show_maps_and_clear_maps() {
    let m = EffectsManager::new();
    m.set_running_effect_count(9);
    assert!(m.do_effect_cheat(&mut cmd(&["kill"])));
    assert_eq!((m.running_effect_count(), m.deferred_activation()), (0, 1));
    assert!(m.do_effect_cheat(&mut cmd(&["showMaps"])));
    assert_eq!(m.show_maps(), 1);
    assert!(m.do_effect_cheat(&mut cmd(&["showMaps"])));
    assert_eq!(m.show_maps(), 0);
    let maps = EffectMaps::new();
    *maps.maps.borrow_mut() = vec![vec![1.0, 2.0], vec![3.0]];
    *m.effect_maps.borrow_mut() = Some(maps.clone());
    assert!(m.do_effect_cheat(&mut cmd(&["clearMaps"])));
    assert_eq!(*maps.maps.borrow(), vec![vec![0.0, 0.0], vec![3.0]]);
    assert!(m.cheat_effects.borrow().is_empty());
}

/// No argument: slot 0 created (resize to 1) and false. A leading number picks the slot and
/// is erased; with nothing after it the result is false too.
#[test]
fn slot_index_and_no_name() {
    let m = EffectsManager::new();
    assert!(!m.do_effect_cheat(&mut cmd(&[])));
    assert_eq!(m.cheat_effects.borrow().len(), 1);
    assert!(!m.do_effect_cheat(&mut cmd(&["3"])));
    assert_eq!(m.cheat_effects.borrow().len(), 4);
}

#[test]
fn unknown_effect_reports_no_such_effect() {
    install();
    let m = EffectsManager::new();
    assert!(m.do_effect_cheat(&mut cmd(&["2", "nope"])));
    let log = log_take();
    assert!(log.contains("view.SetErrorReportString("), "{log}");
    assert_eq!(m.cheat_effects.borrow().len(), 3);
    assert!(m.cheat_effects.borrow().iter().all(std::option::Option::is_none));
    uninstall();
}

/// "prop": SetEffectType("pothole") without a name, the cursor position with the terrain
/// altitude, `InsertOccupant(AsOccupant()`, 0) and StartEffect(true); with a name and x z the
/// given ones. Without a class object nothing happens.
#[test]
fn prop_places_a_prop_visual_effect() {
    install();
    let prop = Rc::new(StubProp { occupant: Rc::new(StubOccupant) });
    let m = EffectsManager::new();
    m.set_cursor_xz([3.0, 5.0]);
    // without a framework COM() has no class object: nothing happens
    assert!(m.do_effect_cheat(&mut cmd(&["prop"])));
    assert_eq!(log_take(), "");
    PROP.with(|p| *p.borrow_mut() = Some(prop.clone()));
    let world = av_testkit::api::World::builder()
        .classes(&[framework::class_registry::ComClass::new(CLSID_PROP_OCCUPANT_VISUAL_EFFECT, make_prop)])
        .no_resources()
        .build();
    install();
    assert!(m.do_effect_cheat(&mut cmd(&["prop"])));
    let log = log_take();
    let order = [
        "prop.SetEffectType(",
        "tm.GetAltitude(3,5)",
        "prop.AsOccupant()",
        "occ.SetPosition(",
        "om.InsertOccupant(",
        "prop.StartEffect(0x1)",
    ];
    let mut at = 0;
    for o in order {
        let k = log[at..].find(o).unwrap_or_else(|| panic!("{o} missing or out of order in {log}"));
        at += k + o.len();
    }
    assert!(m.do_effect_cheat(&mut cmd(&["prop", "fire", "7", "8"])));
    let log = log_take();
    assert!(log.contains("tm.GetAltitude(7,8)"), "{log}");
    uninstall();
    drop(world);
    PROP.with(|p| *p.borrow_mut() = None);
}

/// An existing slot effect is stopped first: Stop(1) with "softStop" (kept as the name) or
/// no argument, else Stop(0) and the argument erased.
#[test]
fn existing_slot_effect_is_stopped() {
    install();
    let m = EffectsManager::new();
    let e: Rc<dyn VisualEffectInterface> = Rc::new(StubOldEffect);
    let put = || *m.cheat_effects.borrow_mut() = vec![Some(e.clone())];
    put();
    assert!(!m.do_effect_cheat(&mut cmd(&[])));
    assert!(log_take().contains("old.Stop(0x1)"));
    put();
    assert!(m.do_effect_cheat(&mut cmd(&["softStop"])));
    let log = log_take();
    assert!(log.contains("old.Stop(0x1)") && log.contains("view.SetErrorReportString("), "{log}");
    put();
    let mut c = cmd(&["other", "nope"]);
    assert!(m.do_effect_cheat(&mut c));
    assert!(log_take().contains("old.Stop(0x0)"));
    assert_eq!(c.args(), ["nope".to_string()]);
    uninstall();
}

/// A known effect is created into its slot and started; with 2 arguments its source
/// transform is at the cursor with the terrain altitude + 4.
#[test]
fn known_effect_is_created_and_started() {
    install();
    let m = EffectsManager::new();
    {
        let mut st = m.collection.s.borrow_mut();
        st.effects.push(FxEffectDescription::default());
        st.effect_index.insert("fx".to_string(), 0);
    }
    m.set_cursor_xz([1.5, 2.5]);
    assert!(m.do_effect_cheat(&mut cmd(&["fx"])));
    let log = log_take();
    assert!(log.contains("tm.GetAltitude(1.5,2.5)"), "{log}");
    let e = m.cheat_effects.borrow()[0].clone().expect("slot 0 holds the created effect");
    assert!(e.is_started(), "Start(0) after the transform");
    uninstall();
}

/// "save": calls `EnableResourceSaving`, then `ParseFiles` (with no files, so it succeeds), and
/// reports no error.
#[test]
fn save_enables_resource_saving_and_parses() {
    install();
    let m = EffectsManager::new();
    let parser = crate::effects_parser::EffectsParser::new();
    *m.effects_parser.borrow_mut() = Some(parser.clone());
    *m.file_parser.borrow_mut() = Some(FileParser::new());
    assert!(m.do_effect_cheat(&mut cmd(&["save"])));
    assert!(parser.resource_saving());
    let log = log_take();
    assert!(log.contains("view.SetErrorReportString("), "{log}");
    uninstall();
}

/// The `SL::spRM` slots "load" uses: `GetPrivateResource` hands out the resource.
struct LoadRm(Rc<crate::effects_resource::EffectsResource>, RefCell<Vec<(PersistResourceKey, u32)>>);
impl ::av_res::exemplar_cache::PersistResourceManagerSlots for LoadRm {
    fn get_private_resource(&self, key: &PersistResourceKey, iid: u32) -> Option<framework::DynObj> {
        self.1.borrow_mut().push((*key, iid));
        Some(framework::answer!(dyn EffectsResourceInterface, self.0.clone()))
    }
    fn get_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn db_segment_keys(&self, _: u32) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn find_db_segment_by_id(&self, _: u32) -> Option<Rc<dyn PersistDBSegment>> {
        unreachable!()
    }
    fn find_db_segment_for_key(&self, _: &PersistResourceKey) -> Option<Rc<dyn PersistDBSegment>> {
        unreachable!()
    }
    fn force_garbage_collection(&self) -> bool {
        unreachable!()
    }
    fn get_available_resource_list(
        &self,
        _: Option<&dyn Fn(&PersistResourceKey) -> bool>,
    ) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn get_available_resource_list_for_type(&self, _: u32) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn get_new_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn register_db_segment_back(&self, _: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!()
    }
    fn save_resource(
        &self,
        _: &Rc<dyn PersistResourceInterface>,
        _: &PersistResourceKey,
        _: Option<&Rc<dyn PersistDBSegment>>,
    ) -> bool {
        unreachable!()
    }
    fn test_for_key(&self, _: &PersistResourceKey) -> bool {
        unreachable!()
    }
    fn unregister_db_segment(&self, _: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!()
    }
}

/// "load": the resource {0xea5118b0, 0xea5118b1, 1} by EffectsResourceInterface, its effects
/// added to the manager's collection between Begin/EndCollection.
#[test]
fn load_adds_the_effects_resource_to_the_collection() {
    let res = crate::effects_resource::EffectsResource::new();
    {
        let mut st = res.collection.s.borrow_mut();
        st.effects.push(FxEffectDescription::default());
        st.effect_index.insert("smoke".to_string(), 0);
    }
    let rm = Rc::new(LoadRm(res, RefCell::new(Vec::new())));
    ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(rm.clone()))));
    let m = EffectsManager::new();
    // One camera distance: EndCollection does not ask ViewUtilities for the zoom.
    m.collection.s.borrow_mut().camera.zoom_heights = vec![100.0];
    assert!(!m.has_visual_effect_impl("smoke"));
    assert!(m.do_effect_cheat(&mut cmd(&["load"])));
    assert!(m.has_visual_effect_impl("smoke"));
    let calls = rm.1.borrow().clone();
    assert_eq!(calls.len(), 1);
    let (k, iid) = calls[0];
    assert_eq!((k.type_id, k.group_id, k.instance_id, iid), (0xea51_18b0, 0xea51_18b1, 1, IID_EFFECTS_RESOURCE));
    ctx().set_rm(None);
}

#[test]
fn x86_truncation() {
    assert_eq!(cvttsd2si(2.9), 2);
    assert_eq!(cvttsd2si(-2.9), -2);
    assert_eq!(cvttsd2si(f64::NAN), i32::MIN);
    assert_eq!(cvttsd2si(3e9), i32::MIN);
    let t = cheat_identity_transform();
    assert_eq!((t.generation, t.flags, t.trans_scale), (0, 0, [0.0, 0.0, 0.0, 1.0]));
    assert_eq!([t.rot.rows[0].x, t.rot.rows[1].y, t.rot.rows[2].z], [1.0; 3]);
}
