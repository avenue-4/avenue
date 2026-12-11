//! The platform half of av_render's `config_rule_manager/tests_city_detail_auto.rs` (split there with
//! the carve, step 3a): `GatherInformation`'s cpuSpeed comes from the app's `HostSystemInfo`, which
//! must answer what the original logged on this Mac (`cpuSpeed = 2400`); av_render's test feeds
//! that value to the real Graphics Rules.sgr.

#[cfg(target_arch = "aarch64")]
use ::av_render::config_rule_manager::ConfigSystemInfo;

#[test]
fn host_cpu_speed_is_the_one_the_original_logged() {
    #[cfg(target_arch = "aarch64")]
    assert_eq!(crate::platform::HostSystemInfo.cpu_speed(), 2400, "the translated hw.cpufrequency_max / 1e6");
    assert_eq!(crate::platform::cpu_speed_from_frequency(2_400_000_000), 2400);
    assert_eq!(crate::platform::cpu_speed_from_frequency(1_999_999), 1);
}
