use std::collections::BTreeMap;
use std::sync::Mutex;

pub const CLIPBOARD_MANAGER_IID: u32 = 132907024;
pub const CLIPBOARD_DATA_IID: u32 = 132907014;
pub const CLIPBOARD_SERVICE_ID: u32 = 669777917;
pub const CLIPBOARD_SERVICE_PRIORITY: i32 = 1250100;
pub const CLIPBOARD_TEXT_TYPE: u32 = 1743519773;
pub const CLIPBOARD_CHANGE_MSG: u32 = 2280390693;

/// Data item stored in a clipboard slot.
/// Original: ClipboardManagerClipboardData — wraps typed data with AddRef/Release.
#[derive(Debug, Clone)]
pub struct ClipboardData {
    data_type: u32,
    data: Vec<u8>,
}

impl ClipboardData {
    pub fn new(data_type: u32, payload: Vec<u8>) -> Self {
        Self { data_type, data: payload }
    }

    pub fn data_type(&self) -> u32 {
        self.data_type
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }
}

/// Single clipboard instance holding data items keyed by type, with change notification and thread-safe access guarded by a critical section.
pub struct Clipboard {
    id: u32,
    initialized: bool,
    change_notification_enabled: bool,
    change_count: u32,
    suppress_notifications: u32,
    items: BTreeMap<u32, ClipboardData>,
    lock: Mutex<()>,
}

impl Clipboard {
    pub fn new() -> Self {
        Self {
            id: u32::MAX - 2,
            initialized: false,
            change_notification_enabled: false,
            change_count: 0,
            suppress_notifications: 0,
            items: BTreeMap::new(),
            lock: Mutex::new(()),
        }
    }

    pub fn init(&mut self) -> bool {
        let _guard = self.lock.lock().unwrap();
        if !self.initialized {
            self.initialized = true;
        }
        true
    }

    pub fn shutdown(&mut self) -> bool {
        let _guard = self.lock.lock().unwrap();
        if self.initialized {
            self.items.clear();
            self.initialized = false;
        }
        true
    }

    pub fn get_id(&self) -> u32 {
        self.id
    }

    pub fn set_id(&mut self, id: u32) {
        self.id = id;
    }

    pub fn get_change_notification_enabled(&self) -> bool {
        self.change_notification_enabled
    }

    pub fn set_change_notification_enabled(&mut self, enabled: bool) {
        self.change_notification_enabled = enabled;
    }

    pub fn get_change_count(&self) -> u32 {
        self.change_count
    }

    pub fn is_data_type_available(&self, data_type: u32) -> bool {
        let _guard = self.lock.lock().unwrap();
        self.items.contains_key(&data_type)
    }

    pub fn get_available_data_types(&self) -> Vec<u32> {
        let _guard = self.lock.lock().unwrap();
        self.items.keys().copied().collect()
    }

    pub fn get_data(&self, data_type: u32) -> Option<&ClipboardData> {
        self.items.get(&data_type)
    }

    pub fn set_data(&mut self, item: ClipboardData, clear_first: bool) -> bool {
        let data_type = item.data_type();
        if clear_first && !self.items.is_empty() {
            self.suppress_notifications += 1;
            self.items.clear();
            self.suppress_notifications -= 1;
        }
        if self.items.contains_key(&data_type) {
            self.suppress_notifications += 1;
            self.items.remove(&data_type);
            self.suppress_notifications -= 1;
        }
        self.items.insert(data_type, item);
        self.change_count += 1;
        true
    }

    pub fn clear(&mut self, data_type: Option<u32>) {
        if let Some(dt) = data_type {
            if self.items.remove(&dt).is_some() {
                self.change_count += 1;
            }
        } else {
            self.items.clear();
            self.change_count += 1;
        }
    }

    pub fn get_clipboard_text(&self) -> Option<String> {
        let data = self.items.get(&CLIPBOARD_TEXT_TYPE)?;
        Some(String::from_utf8_lossy(&data.data).into_owned())
    }

    pub fn set_clipboard_text(&mut self, text: &str, clear_first: bool) -> bool {
        let data = ClipboardData::new(CLIPBOARD_TEXT_TYPE, text.as_bytes().to_vec());
        self.set_data(data, clear_first)
    }

    pub fn item_count(&self) -> usize {
        self.items.len()
    }
}

impl Default for Clipboard {
    fn default() -> Self {
        Self::new()
    }
}

/// Clipboard manager service managing multiple clipboards by ID.
/// `ServiceID`: 669777917, Priority: 1250100
pub struct ClipboardManager {
    clipboards: BTreeMap<u32, Clipboard>,
    initialized: bool,
}

impl ClipboardManager {
    pub fn new() -> Self {
        Self { clipboards: BTreeMap::new(), initialized: false }
    }

    pub fn init(&mut self) -> bool {
        if !self.initialized {
            self.initialized = true;
            let mut default_clipboard = Clipboard::new();
            default_clipboard.set_id(0);
            default_clipboard.init();
            self.clipboards.insert(0, default_clipboard);
        }
        true
    }

    pub fn shutdown(&mut self) -> bool {
        if self.initialized {
            self.initialized = false;
            self.remove_clipboard(u32::MAX);
        }
        true
    }

    pub fn get_clipboard_count(&self) -> usize {
        self.clipboards.len()
    }

    pub fn get_clipboard(&self, id: u32) -> Option<&Clipboard> {
        self.clipboards.get(&id)
    }

    pub fn get_clipboard_mut(&mut self, id: u32) -> Option<&mut Clipboard> {
        self.clipboards.get_mut(&id)
    }

    /// Adds a clipboard while holding the lock. Any existing clipboard with the same ID is first removed (shut down and released), then the new one is taken, initialised and inserted into the ID map. Always returns true. The `Clipboard` passed in is the reference being taken.
    pub fn add_clipboard(&mut self, mut clipboard: Clipboard) -> bool {
        let id = clipboard.get_id();
        self.remove_clipboard(id);
        clipboard.init();
        self.clipboards.insert(id, clipboard);
        true
    }

    pub fn remove_clipboard(&mut self, id: u32) -> bool {
        if id == u32::MAX {
            for (_, mut cb) in self.clipboards.drain_filter_compat() {
                cb.shutdown();
            }
            return true;
        }
        if let Some(mut cb) = self.clipboards.remove(&id) {
            cb.shutdown();
            true
        } else {
            false
        }
    }

    pub fn get_clipboard_ids(&self) -> Vec<u32> {
        self.clipboards.keys().copied().collect()
    }
}

impl Default for ClipboardManager {
    fn default() -> Self {
        Self::new()
    }
}

trait DrainFilterCompat<K, V> {
    fn drain_filter_compat(&mut self) -> Vec<(K, V)>;
}

impl<K: Ord + Clone, V> DrainFilterCompat<K, V> for BTreeMap<K, V> {
    fn drain_filter_compat(&mut self) -> Vec<(K, V)> {
        let keys: Vec<K> = self.keys().cloned().collect();
        let mut result = Vec::new();
        for key in keys {
            if let Some(val) = self.remove(&key) {
                result.push((key, val));
            }
        }
        result
    }
}

#[cfg(test)]
mod tests;
