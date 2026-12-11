//! B0034: the "cheats disabled" notification of `EnableCheatCodes` had a wrong ID (0x69d9e7c3).

use av_city::cheat_code_manager::MSG_CHEATS_DISABLED;

/// Sends the "off" notification when cheat codes are disabled, using the id `0x69d9a743`.
/// Listeners subscribed to `0x69d9e7c3` never receive this notification, because it is sent under `0x69d9a743`.
#[test]
fn cheats_disabled_message_is_the_original_immediate() {
    assert_eq!(MSG_CHEATS_DISABLED, 0x69d9_a743);
}
