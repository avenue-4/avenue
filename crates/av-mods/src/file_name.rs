//! What makes a file name safe to create on every platform the host runs on.

/// Whether `name` is a Windows device name (`CON`, `NUL`, `COM1`, ...), with or without an extension. Such a name
/// opens the device instead of a file, so it is refused everywhere to keep packages portable.
pub(crate) fn is_windows_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit()
            && upper.as_bytes()[3] != b'0')
}

/// Whether one path segment is a problem on Windows: a device name, a trailing dot or space (silently stripped, so
/// two names can alias one file), a stream separator or a NUL.
pub(crate) fn is_unsafe_segment(segment: &str) -> bool {
    segment.contains([':', '\0']) || segment.ends_with(['.', ' ']) || is_windows_reserved(segment)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_names_are_reserved_in_any_case_and_with_an_extension() {
        for name in ["CON", "con", "Nul.txt", "aux.tar.gz", "COM1", "lpt9.dat", "PRN"] {
            assert!(is_windows_reserved(name), "{name}");
        }
        for name in ["console", "COM0", "COM10", "lpt", "a.con", "readme"] {
            assert!(!is_windows_reserved(name), "{name}");
        }
    }

    #[test]
    fn segments_with_streams_nul_or_trailing_dots_are_unsafe() {
        for name in ["file:stream", "a\0b", "name.", "name ", "CON"] {
            assert!(is_unsafe_segment(name), "{name:?}");
        }
        assert!(!is_unsafe_segment("fine.txt"));
    }
}
