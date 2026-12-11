//! The system queries the game makes through the framework. The queries themselves live in the OS module ([`crate::os`]); this module exposes what the game sees of them.

/// Reports total and free system memory in MB, each rounded up to a multiple of 4. The query comes from the OS module ([`crate::os::system_memory`]; Mach on macOS).
/// If the query fails, returns the fallback values of 128 Mi total and 16 Mi free, with `false`. Returns `(ok, memory, free)`.
pub fn get_system_memory() -> (bool, u32, u32) {
    match crate::os::system_memory() {
        Some((total, free)) => (true, total, free),
        None => (false, 0x0800_0000, 0x0100_0000),
    }
}

/// Fetches the user's full name via [`crate::os::full_user_name`]. On success, sets `out` to the name and returns true.
/// Otherwise sets `out` to `*default` if given, else "?", and returns false.
pub fn get_user_name(out: &mut crate::string::EngineString, default: Option<&crate::string::EngineString>) -> bool {
    if let Some(name) = crate::os::full_user_name() {
        *out = crate::string::EngineString::from_str(&String::from_utf8_lossy(&name));
        true
    } else {
        *out = match default {
            Some(d) => crate::string::EngineString::from_str(d.as_str()),
            None => crate::string::EngineString::from_str("?"),
        };
        false
    }
}
