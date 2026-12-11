use std::collections::HashMap;

use avenue_mod_api::{CellXZ, Command, Holder, JobId, JobKind, Money, ZoneType};

use super::*;

/// A host with settings in a map and a log in a vector.
#[derive(Default)]
struct Fake {
    settings: HashMap<&'static str, SettingValue>,
    lines: Vec<String>,
}

impl SimView for Fake {
    fn date(&self) -> Date {
        Date { day_number: 0, day: 1, month: 1, year: 2000 }
    }
    fn funds(&self) -> Money {
        Money(0)
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (0, 0)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn setting(&self, key: &str) -> Option<SettingValue> {
        self.settings.get(key).cloned()
    }
    fn attachment(&self, _holder: Holder, _name: &str) -> Option<Vec<u8>> {
        None
    }
}

impl SimHost for Fake {
    fn command(&mut self, _c: Command) {}
    fn rand(&mut self) -> u32 {
        0
    }
    fn log(&mut self, line: &str) {
        self.lines.push(line.into());
    }
    fn spawn_job(&mut self, _kind: JobKind, _input: &[u8], _join_after_ticks: u32) -> JobId {
        unreachable!("the mod starts no jobs")
    }
}

fn month(m: u8) -> MonthEvent {
    MonthEvent { date: Date { day_number: 2_451_545 + u32::from(m) * 30, day: 1, month: m, year: 2000 } }
}

#[test]
fn subscribes_to_the_month_hook_only() {
    struct Spy(Vec<Hook>, usize);
    impl Registrar for Spy {
        fn subscribe(&mut self, hook: Hook) {
            self.0.push(hook);
        }
        fn share(&mut self, _f: f32) {}
        fn attachment(&mut self, _t: &'static dyn avenue_mod_api::AnyAttachment) {}
        fn setting(&mut self, _s: SettingSpec) {
            self.1 += 1;
        }
        fn job_kind(&mut self, _k: JobKind) {}
        fn system(&mut self, _s: avenue_mod_api::SystemSpec) {}
        fn lot_part(&mut self, _l: avenue_mod_api::LotConfigId, _p: Box<dyn avenue_mod_api::LotPart>) {}
        fn building_part(&mut self, _b: avenue_mod_api::BuildingTypeId, _p: Box<dyn avenue_mod_api::BuildingPart>) {}
        fn network_part(&mut self, _n: avenue_mod_api::NetworkType, _p: Box<dyn avenue_mod_api::NetworkPart>) {}
        fn vehicle_part(&mut self, _v: avenue_mod_api::VehicleType, _p: Box<dyn avenue_mod_api::VehiclePart>) {}
    }
    let mut spy = Spy(vec![], 0);
    MonthlyReport::default().register(&mut spy);
    assert_eq!(spy.0, [Hook::Month]);
    assert_eq!(spy.1, 4);
}

#[test]
fn logs_each_month_with_defaults() {
    let m = MonthlyReport::default();
    let mut host = Fake::default();
    m.month(&mut host, &mut month(1));
    m.month(&mut host, &mut month(2));
    assert_eq!(host.lines, ["Month 1/2000", "Month 2/2000"]);
    assert_eq!(m.months_seen(), 2);
}

#[test]
fn settings_apply_at_once_and_disabled_logs_nothing() {
    let m = MonthlyReport::default();
    let mut host = Fake::default();
    host.settings.insert("every", SettingValue::Int(2));
    host.settings.insert("style", SettingValue::Int(1));
    host.settings.insert("prefix", SettingValue::Text("M".into()));
    for i in 1..=4 {
        m.month(&mut host, &mut month(i));
    }
    assert_eq!(host.lines, ["M 02/2000 (day number 2451605)", "M 04/2000 (day number 2451665)"]);
    host.settings.insert("enabled", SettingValue::Bool(false));
    m.month(&mut host, &mut month(6));
    assert_eq!(host.lines.len(), 2);
}
