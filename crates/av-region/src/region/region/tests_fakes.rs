use super::*;

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static QUIET: Cell<bool> = const { Cell::new(false) };
}
fn log(s: &str) {
    if !s.ends_with("Ref") && !s.ends_with("Release") || !QUIET.with(std::cell::Cell::get) {
        LOG.with(|l| l.borrow_mut().push_str(s));
    }
}

struct City {
    label: char,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    tut: i32,
    refs: Cell<i32>,
    /// The app's serial number, name and save file path.
    serial: Cell<i32>,
    name: String,
    path: RefCell<String>,
}
impl Object for City {
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => {
                log(&format!(" {}.AddRef", self.label));
                self.refs.set(self.refs.get() + 1);
                self.refs.get().cast_unsigned()
            }
            framework::refcount::Op::Release => {
                log(&format!(" {}.Release", self.label));
                self.refs.set(self.refs.get() - 1);
                self.refs.get().cast_unsigned()
            }
            framework::refcount::Op::Get => 1,
        }
    }
}
impl RegionalCityInterface for City {
    fn shutdown(&self) -> bool {
        log(&format!(" {}.Shutdown", self.label));
        true
    }
    fn get_position(&self, out_x: &mut i32, out_z: &mut i32) {
        log(&format!(" {}.GetPosition", self.label));
        (*out_x, *out_z) = (self.x, self.y);
    }
    fn get_city_size(&self, out_width: &mut i32, out_height: &mut i32) {
        log(&format!(" {}.GetCitySize", self.label));
        (*out_width, *out_height) = (self.w, self.h);
    }
    fn get_city_save_file_path(&self, out_string: &mut EngineString) {
        log(&format!(" {}.GetCitySaveFilePath", self.label));
        if !self.path.borrow().is_empty() {
            *out_string = EngineString::from_str(&self.path.borrow());
        }
    }
    fn set_position(&self, x: i32, y: i32, visible: bool) {
        log(&format!(" {}.SetPosition({x},{y},{})", self.label, i32::from(visible)));
    }
    fn get_city_serial_number(&self) -> i32 {
        log(&format!(" {}.GetCitySerialNumber", self.label));
        self.serial.get()
    }
    fn set_city_serial_number(&self, city_serial_number: u32) {
        log(&format!(" {}.SetCitySerialNumber({city_serial_number})", self.label));
        self.serial.set(city_serial_number.cast_signed());
    }
    fn set_city_save_file_path(&self, string: &EngineString) {
        log(&format!(" {}.SetCitySaveFilePath({})", self.label, rel(string.as_str())));
    }
    fn get_city_name(&self, out_string: &mut EngineString) {
        log(&format!(" {}.GetCityName", self.label));
        *out_string = EngineString::from_str(&self.name);
    }
    fn get_tutorial_guid(&self) -> i32 {
        log(&format!(" {}.GetTutorialGUID", self.label));
        self.tut
    }
    fn init(&self) -> bool {
        unreachable!("init")
    }
    fn set_city_size(&self, _size_x: i32, _size_z: i32) {
        unreachable!("set_city_size")
    }
    fn get_population(&self) -> i32 {
        unreachable!("get_population")
    }
    fn get_commercial_jobs(&self) -> i32 {
        unreachable!("get_commercial_jobs")
    }
    fn get_industrial_jobs(&self) -> i32 {
        unreachable!("get_industrial_jobs")
    }
    fn get_workforce_percentage(&self) -> Percentage {
        unreachable!("get_workforce_percentage")
    }
    fn get_mayor_rating(&self) -> i32 {
        unreachable!("get_mayor_rating")
    }
    fn get_difficulty_level(&self) -> i32 {
        unreachable!("get_difficulty_level")
    }
    fn get_tax_rate(&self, _value: u32) -> f32 {
        unreachable!("get_tax_rate")
    }
    fn get_population_by_type(&self, _value: u32) -> i32 {
        unreachable!("get_population_by_type")
    }
    fn get_extrapolated_population(&self, _value: u32) -> i32 {
        unreachable!("get_extrapolated_population")
    }
    fn get_allowable_extrapolation(&self, _value: u32) -> i32 {
        unreachable!("get_allowable_extrapolation")
    }
    fn extrapolate_growth(&self, _city_id: u32, _growth_rate: f32) {
        unreachable!("extrapolate_growth")
    }
    fn find_connection(&self, _connection_type: i32, _x: i32, _z: i32) -> Option<Rc<dyn NeighborConnectionInterface>> {
        unreachable!("find_connection")
    }
    fn get_all_connections(&self, _out_neighbor_connections: &mut Vec<Rc<dyn NeighborConnectionInterface>>) {
        unreachable!("get_all_connections")
    }
    fn change_symmetric_connection(
        &self,
        _neighbor_connection: Option<&Rc<dyn NeighborConnectionInterface>>,
        _symmetric: bool,
    ) {
        unreachable!("change_symmetric_connection")
    }
    fn setup_preferences(&self, _out_new_city_preferences: &mut NewCityPrefs) {
        unreachable!("setup_preferences")
    }
    fn update_city_cache_from_preferences(&self, _out_new_city_preferences: &mut NewCityPrefs) {
        unreachable!("update_city_cache_from_preferences")
    }
    fn setup_city(&self, _city: Option<&Rc<dyn CityInterface>>) {
        unreachable!("setup_city")
    }
    fn update_city_cache_from_city(&self, _city: Option<&Rc<dyn CityInterface>>) {
        unreachable!("update_city_cache_from_city")
    }
    fn get_original_language_and_country(&self, _out_language: &mut i32, _out_country: &mut i32) -> bool {
        unreachable!("get_original_language_and_country")
    }
    fn get_last_language_and_country(&self, _out_language: &mut i32, _out_country: &mut i32) -> bool {
        unreachable!("get_last_language_and_country")
    }
    fn set_city_name(&self, _string: &EngineString) {
        unreachable!("set_city_name")
    }
    fn get_mayor_name(&self, _out_string: &mut EngineString) {
        unreachable!("get_mayor_name")
    }
    fn set_mayor_name(&self, _string: &EngineString) {
        unreachable!("set_mayor_name")
    }
    fn get_utility_advisor_name(&self, _out_name: &mut EngineString) {
        unreachable!("get_utility_advisor_name")
    }
    fn set_utility_advisor_name(&self, _name: &EngineString) {
        unreachable!("set_utility_advisor_name")
    }
    fn get_city_description(&self, _out_description: &mut EngineString) {
        unreachable!("get_city_description")
    }
    fn set_city_description(&self, _description: &EngineString) {
        unreachable!("set_city_description")
    }
    fn get_birth_date(&self) -> i32 {
        unreachable!("get_birth_date")
    }
    fn set_birth_date(&self, _birth_date: u32) {
        unreachable!("set_birth_date")
    }
    fn get_established(&self) -> bool {
        unreachable!("get_established")
    }
    fn set_established(&self, _established: bool) {
        unreachable!("set_established")
    }
    fn get_world_position(&self, _out_x: &mut f32, _out_z: &mut f32) {
        unreachable!("get_world_position")
    }
    fn set_world_position(&self, _x: f32, _z: f32) {
        unreachable!("set_world_position")
    }
    fn get_world_base_elevation(&self) -> f32 {
        unreachable!("get_world_base_elevation")
    }
    fn set_world_base_elevation(&self, _world_base_elevation: f32) {
        unreachable!("set_world_base_elevation")
    }
    fn get_world_hemisphere(&self) -> i32 {
        unreachable!("get_world_hemisphere")
    }
    fn get_budget(&self) -> f64 {
        unreachable!("get_budget")
    }
    fn set_budget(&self, _budget: f64) {
        unreachable!("set_budget")
    }
    fn get_income(&self) -> f64 {
        unreachable!("get_income")
    }
    fn set_income(&self, _income: f64) {
        unreachable!("set_income")
    }
    fn get_exported(&self, _kind: i32) -> f64 {
        unreachable!("get_exported")
    }
    fn set_exported(&self, _kind: i32, _exported: f64) {
        unreachable!("set_exported")
    }
    fn get_imported(&self, _kind: i32) -> f64 {
        unreachable!("get_imported")
    }
    fn set_imported(&self, _kind: i32, _imported: f64) {
        unreachable!("set_imported")
    }
    fn get_produced(&self, _kind: i32) -> f64 {
        unreachable!("get_produced")
    }
    fn set_produced(&self, _kind: i32, _produced: f64) {
        unreachable!("set_produced")
    }
    fn get_demanded(&self, _kind: i32) -> f64 {
        unreachable!("get_demanded")
    }
    fn set_demanded(&self, _kind: i32, _demanded: f64) {
        unreachable!("set_demanded")
    }
    fn get_cost_per_unit(&self, _kind: i32) -> f64 {
        unreachable!("get_cost_per_unit")
    }
    fn set_cost_per_unit(&self, _kind: i32, _cost: f64) {
        unreachable!("set_cost_per_unit")
    }
    fn get_commodity_balance(&self, _kind: i32) -> f64 {
        unreachable!("get_commodity_balance")
    }
    fn set_tutorial_guid(&self, _tutorial_guid: i32) {
        unreachable!("set_tutorial_guid")
    }
    fn is_tutorial(&self) -> bool {
        unreachable!("is_tutorial")
    }
    fn update_local_deals(&self) -> bool {
        unreachable!("update_local_deals")
    }
    fn set_local_deals(&self, _out_neighbor_deals: &mut Vec<Rc<dyn NeighborDealInterface>>) -> bool {
        unreachable!("set_local_deals")
    }
    fn get_local_deals(&self, _out_neighbor_deals: &mut Vec<Rc<dyn NeighborDealInterface>>) -> bool {
        unreachable!("get_local_deals")
    }
    fn update_import_export(&self) -> bool {
        unreachable!("update_import_export")
    }
    fn get_points_of_interest(
        &self,
        _point_of_interest_type: RegionalCity_PointOfInterestType,
        _out_point_of_interests: &mut Vec<RegionalCity_PointOfInterest>,
    ) {
        unreachable!("get_points_of_interest")
    }
}

#[allow(clippy::too_many_arguments)]
fn city_of(label: char, x: i32, y: i32, w: i32, h: i32, tut: i32, serial: i32, name: &str, path: String) -> Rc<City> {
    Rc::new(City {
        label,
        x,
        y,
        w,
        h,
        tut,
        refs: Cell::new(1),
        serial: Cell::new(serial),
        name: name.to_string(),
        path: RefCell::new(path),
    })
}
thread_local! {
    /// The scratch base the driver strips from logged paths.
    static BASE: RefCell<String> = const { RefCell::new(String::new()) };
}
fn rel(p: &str) -> String {
    BASE.with(|b| p.strip_prefix(b.borrow().as_str()).map_or_else(|| p.to_string(), str::to_string))
}
fn label(cs: &[Rc<City>], c: &Rc<dyn RegionalCityInterface>) -> char {
    let p = Rc::as_ptr(c).cast::<()>();
    cs.iter().find(|x| Rc::as_ptr(x).cast::<()>() == p).map_or('?', |x| x.label)
}
fn scratch(tag: &str) -> String {
    let d = std::env::temp_dir().join(format!("r7_o0_05_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    format!("{}/", d.display())
}

thread_local! {
    static CS17: RefCell<Vec<Rc<City>>> = const { RefCell::new(Vec::new()) };
    static LOAD17: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Reads the fake city whose label is the first character of the file name.
fn read_fake_by_label(path: &EngineString) -> Option<Rc<dyn RegionalCityInterface>> {
    let name = path.as_str().rsplit('/').next()?;
    let l = name.chars().next()?;
    CS17.with(|cs| cs.borrow().iter().find(|c| c.label == l).map(|c| c.clone() as Rc<dyn RegionalCityInterface>))
}

/// The original lists a region directory and keeps its cities in that listing order, whatever the
/// file times are: two cities on the same tile, the second file by name being the newer, stay
/// first-by-name first, so the city placed first wins the tile and the other becomes overflow.
#[test]
fn directory_order_is_kept_for_overlapping_cities_whatever_the_file_times() {
    let base = scratch("dir_order_overlap");
    let (old, new) = (format!("{base}A Old.sc4"), format!("{base}B New.sc4"));
    std::fs::write(&old, "old").unwrap();
    std::fs::write(&new, "new").unwrap();
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::File::options().write(true).open(&old).unwrap().set_modified(past).unwrap();
    let a = city_of('A', 0, 0, 1, 1, 0, 1, "Old", old.clone());
    let b = city_of('B', 0, 0, 1, 1, 0, 1, "New", new.clone());
    CS17.with(|cs| *cs.borrow_mut() = vec![a.clone(), b.clone()]);
    let saved = region_seams();
    set_region_seams(RegionSeams { read_regional_city: read_fake_by_label, ..saved });
    let mut list: Vec<Rc<dyn RegionalCityInterface>> = Vec::new();
    assert!(RegionImpl::new().load_cities_from_directory(&mut list, &base));
    set_region_seams(saved);
    let order: Vec<char> = list.iter().map(|x| label(&[a.clone(), b.clone()], x)).collect();
    assert_eq!(order, vec!['A', 'B'], "the older file stays first because its name sorts first");
    let _ = std::fs::remove_dir_all(&base);
}

/// B0408: an overflow city whose download path is taken (same name and serial as another
/// one) gets a free name instead of overwriting it.
#[test]
fn b0408_overflow_never_overwrites_a_download() {
    let base = scratch("b0408_overflow");
    let taken = format!("{base}City_7.sc4");
    assert_eq!(free_download_path(&taken), taken, "free path used as is");
    std::fs::write(&taken, "first").unwrap();
    assert_eq!(free_download_path(&taken), format!("{base}City_7 (1).sc4"));
    std::fs::write(format!("{base}City_7 (1).sc4"), "second").unwrap();
    assert_eq!(free_download_path(&taken), format!("{base}City_7 (2).sc4"));
    assert!(same_file_length(&taken, &taken));
    assert!(!same_file_length(&taken, &format!("{base}missing.sc4")));
    let _ = std::fs::remove_dir_all(&base);
}
