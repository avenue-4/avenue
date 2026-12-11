//! Real data: the shipped "Graphics Rules.sgr" is parsed and applied with the system numbers gathered on this Mac.
//! The expected values come from a reference config log recorded on this machine: `cpuSpeed = 2400`, "Graphic Detail current: 3 recommended: 3".
//! With a `cpuSpeed` of 0, the partial rule "City Detail and Day/Night Settings" falls to "low computer power" (`CityDetail` 1), and city detail manager init then runs `ReduceCityDetail` on a city saved at 3. Kensington loses about 6,000 props and 770 flora.
use super::*;
use crate::rule_parser::tests_parser_ctor_and_register::FakeApplicationInterface;
use ::av_res::res_command_parser::{CommandParserInterface, FileParser};
use av_iface::prelude::ctx;

/// cpuSpeed and videoMemory given (the port's `HostSystemInfo` answers, or others); the rest as
/// the original logged it on this Mac.
struct LoggedSystem(u32, u32);
impl ConfigSystemInfo for LoggedSystem {
    fn user_name(&self) -> String {
        String::new()
    }
    fn module_name(&self) -> String {
        "Sim City 4 Deluxe Edition".into()
    }
    fn module_version(&self) -> String {
        "1.2.1".into()
    }
    fn system_version(&self) -> String {
        "Windows NT 5.1".into()
    }
    fn cpu_name(&self) -> String {
        String::new()
    }
    fn host_name(&self) -> String {
        String::new()
    }
    fn cpu_flags(&self) -> u32 {
        0
    }
    fn cpu_speed(&self) -> u32 {
        self.0
    }
    fn screen_mode(&self) -> [u32; 3] {
        [2056, 1196, 32]
    }
    fn system_memory(&self) -> (u32, u32) {
        (65536, 30032)
    }
    fn graphic_memory(&self, _which: u32) -> u32 {
        self.1
    }
    fn driver_info(&self) -> DriverInfo {
        DriverInfo {
            name: EngineString::from_str("DirectX"),
            fullscreen: 0,
            texture_stages: 2,
            dxt: 1,
            hardware_driver: 1,
        }
    }
    fn antialiasing_enabled(&self) -> bool {
        false
    }
    fn driver_description(&self) -> String {
        String::new()
    }
}

fn graphics_rules() -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("AVENUE_GAMEDATA").map_or_else(|| {
        std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(
            "Library/Application Support/Steam/steamapps/common/SimCity 4 Deluxe/Sim City 4 Deluxe Edition.app/Contents/GameData",
        )
    }, std::path::PathBuf::from);
    let p = dir.join("Graphics Rules.sgr");
    p.exists().then_some(p)
}

/// The auto setting of option group `group` after the real rules, on this Mac's numbers.
fn auto_setting(path: &std::path::Path, group: u32, cpu_speed: u32) -> i32 {
    apply_real_rules(path, cpu_speed, 512).0.get_option_group_auto_setting(tVideoOptionGroup(group))
}

/// The real rules applied (their property sets into a render properties object) on this Mac's
/// numbers with the given cpuSpeed and videoMemory.
fn apply_real_rules(
    path: &std::path::Path,
    cpu_speed: u32,
    video_memory: u32,
) -> (Rc<ConfigRuleManager>, Rc<dyn RenderPropertiesInterface>) {
    let rp: Rc<dyn RenderPropertiesInterface> = crate::render_properties::RenderProperties::new();
    let app = Rc::new(FakeApplicationInterface { rp: Some(rp.clone()), log: RefCell::new(Vec::new()) });
    ctx().set_app(Some(app as Rc<dyn ApplicationInterface>));
    set_config_system_info(Some(Rc::new(LoggedSystem(cpu_speed, video_memory))));
    let m = ConfigRuleManager::new();
    *m.render_properties.borrow_mut() = Some(rp.clone());
    m.gather_information();
    // Parses the config file without a user "Graphics Options.sgr" (scenario runs have an empty user dir) and with `prefsFirstTime` "1" (no preferences yet).
    let fp = FileParser::new();
    let parser = crate::rule_parser::RuleParser::new();
    fp.init();
    fp.set_parser(Some(&(parser.clone() as Rc<dyn CommandParserInterface>)));
    fp.add_input_file_path(path.to_str().unwrap(), 1);
    parser.set_variable("prefsFirstTime", "1");
    assert!(fp.parse_files(), "Graphics Rules.sgr parses");
    std::mem::swap(&mut *m.rules.borrow_mut(), &mut *parser.rules.borrow_mut());
    std::mem::swap(&mut *m.option_groups.borrow_mut(), &mut *parser.option_groups.borrow_mut());
    fp.shutdown();
    m.apply_rules_with(&mut |ps, rp| ps.apply(rp));
    set_config_system_info(None);
    ctx().set_app(None);
    (m, rp)
}

#[test]
fn graphic_detail_matches_the_original_on_this_mac() {
    // The platform half (HostSystemInfo.cpu_speed() is 2400 on this Mac, cpu_speed_from_frequency)
    // is avenue's: src/carved_tests/render_config_rule_manager_city_detail_auto.rs (step 3a).
    let Some(path) = graphics_rules() else {
        eprintln!("skipped: no Graphics Rules.sgr (AVENUE_GAMEDATA)");
        return;
    };
    // Option group 9 = $CityDetail (Graphics Rules.sgr: `set CityDetail 9`).
    // The port's HostSystemInfo answer on this Mac (avenue's carved test checks it is 2400).
    let port = 2400;
    assert_eq!(auto_setting(&path, 9, port), 3, "Graphic Detail recommended (the original's config log)");
    // The old native answer (no hw.cpufrequency_max on arm64): "low computer power".
    assert_eq!(auto_setting(&path, 9, 0), 1);
}

/// "Lotsa vidmem" (`atLeast videoMemory 100` -> `property texBindMaxFree 8`) of the shipped rules. The reference config log on this Mac has `videoMemory = 512` and `texbindmaxfree = 8`, from an accelerator that reports no "VRAM,totalMB" field.
/// The port's video memory query on this machine now gives the same value. The native `IOKit` answer (16 MB, with the PCI display info lookup failing) kept the "Standard hardware" 4.
/// The effects manager passes this value (in MB) to the texture binding pool's free-pool maximum setter.
#[test]
fn tex_bind_max_free_matches_the_original_on_this_mac() {
    let Some(path) = graphics_rules() else {
        eprintln!("skipped: no Graphics Rules.sgr (AVENUE_GAMEDATA)");
        return;
    };
    // kTexBindMaxFree is the third float of RenderProperties (render_properties.rs FLOATS).
    let tex_bind_max_free = |vmem| apply_real_rules(&path, 2400, vmem).1.float_value(2);
    // On Apple silicon, the video memory query on this machine answers 512.
    // The `mac_display` test `this_machine_reports_at_least_16` in avenue asserts this. That module lives in avenue, which depends on this crate, so the test is kept there.
    assert_eq!(tex_bind_max_free(512), 8.0, "the original's config log: videoMemory 512, texbindmaxfree = 8");
    assert_eq!(tex_bind_max_free(16), 4.0, "the old native answer");
}
