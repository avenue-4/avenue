//! `FileChangeNotification` is a stub of the Mac-side class. Its methods only return constants. The class has no vtable, so its methods are inherent.

use std::rc::Rc;

use framework::{EngineString, Object};

/// Frees the heap buffer of the string held in the first field, if that string is in its long (heap-allocated) form.
/// The [`EngineString`] Drop does the same, so nothing else needs freeing.
pub struct FileChangeNotification {
    /// A string: o diretório que `GetWatchedDirectory` copia.
    pub directory: EngineString,
    /// Five words that the constructor zeroes (40 bytes) and nobody reads.
    pub zeroed_words_28: [u64; 5],
}

impl Default for FileChangeNotification {
    fn default() -> Self {
        Self::new()
    }
}

impl FileChangeNotification {
    /// Creates an empty string in the first field: the 24-byte string is zeroed, the string vtable is set, and the trailing field is cleared. The 40 bytes that follow are zeroed too.
    pub fn new() -> Self {
        Self { directory: EngineString::new(), zeroed_words_28: [0; 5] }
    }

    /// Stub: always returns true.
    pub fn init(&self) -> bool {
        true
    }

    /// Stub: always returns true.
    pub fn shutdown(&self) -> bool {
        true
    }

    /// Stub: always returns true.
    pub fn start(&self) -> bool {
        true
    }

    /// Stub: always returns false, so the watcher never reports itself as started.
    pub fn is_started(&self) -> bool {
        false
    }

    /// Stub: always returns true.
    pub fn stop(&self) -> bool {
        true
    }

    /// Copies the stored watched directory into `out` and returns true.
    pub fn get_watched_directory(&self, out: &mut EngineString) -> bool {
        out.copy_from(&self.directory);
        true
    }

    /// Stub: returns true without storing the directory.
    pub fn set_watched_directory(&self, _dir: &EngineString) -> bool {
        true
    }

    /// Stub: returns true and ignores the flags.
    pub fn set_change_type_flags(&self, _flags: u32) -> bool {
        true
    }

    /// Stub: returns true and ignores the flags.
    pub fn set_option_flags(&self, _flags: u32) -> bool {
        true
    }

    /// Stub: the target is ignored. The message target interface (version 1) has no trait in this port yet, so the parameter stays typed as `Object`.
    pub fn set_notification_target(&self, _target: Option<&Rc<dyn Object>>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `get_watched_directory` copies the stored string through the string's copy method and returns true.
    #[test]
    fn get_watched_directory_copies_the_string() {
        let mut n = FileChangeNotification::new();
        n.directory = EngineString::from_str("/tmp/plugins");
        let mut out = EngineString::from_str("old");
        assert!(n.get_watched_directory(&mut out));
        assert_eq!(out.as_str(), "/tmp/plugins");
        assert_eq!(n.zeroed_words_28, [0; 5]);
    }
}
