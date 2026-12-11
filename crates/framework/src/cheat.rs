use crate::cast::*;
use crate::collections::HashMap;
use std::collections::BTreeSet;

/// IID for CheatCodeManagerInterface the interface lookup.
pub const CHEAT_CODE_MANAGER_IID: u32 = 0xA1397F42; // 2701639458 / -1593288926 as i32
/// Service ID.
pub const CHEAT_SERVICE_ID: u32 = 0x69E29ACB; // 1775888203
/// Service priority.
pub const CHEAT_SERVICE_PRIORITY: i32 = 1250000;
/// Notification message type for cheat events.
pub const CHEAT_NOTIFICATION_MSG: u32 = 0x2310B3AC; // 588130220

/// Result of `DoesCheatCodeMatch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheatMatchResult {
    NoMatch,
    PartialMatch(u32),
    ExactMatch(u32),
}

/// History record for cheat usage tracking.
#[derive(Debug, Clone)]
pub struct CheatCodeHistoryRecord {
    pub cheat_id: u32,
    pub date: u32,
    pub action: u32,
    pub extra: u32,
}

/// Registered cheat code association.
#[derive(Debug, Clone)]
struct CheatCodeEntry {
    id: u32,
    code: String,
    should_save: bool,
}

/// Cheat code manager.
///
/// Manages registered cheat code strings and dispatches notifications
/// when cheats are entered. Supports history tracking and state persistence.
pub struct CheatCodeManager {
    entries: Vec<CheatCodeEntry>,
    enabled_states: BTreeSet<u32>,
    history: Vec<CheatCodeHistoryRecord>,
    history_enabled: bool,
    cheats_enabled: bool,
    password_data: Option<Vec<u8>>,
    enable_string: String,
    disable_string: String,
    notifications: HashMap<u32, Vec<u32>>,
}

impl CheatCodeManager {
    pub fn new() -> Self {
        let mut mgr = Self {
            entries: Vec::new(),
            enabled_states: BTreeSet::new(),
            history: Vec::new(),
            history_enabled: true,
            cheats_enabled: true,
            password_data: None,
            enable_string: String::new(),
            disable_string: String::new(),
            notifications: HashMap::default(),
        };
        mgr.set_enable_disable_strings("boolProp enableCheats true", "boolProp enableCheats false");
        mgr
    }

    /// Register a cheat code string with an ID.
    /// Returns false if a code with the same string is already registered.
    pub fn register_cheat_code(&mut self, id: u32, code: &str) -> bool {
        let lower = code.to_ascii_lowercase();
        if self.entries.iter().any(|e| e.code == lower) {
            return false;
        }
        self.entries.push(CheatCodeEntry { id, code: lower, should_save: true });
        true
    }

    pub fn unregister_cheat_code(&mut self, id: u32) -> bool {
        if let Some(pos) = self.entries.iter().position(|e| e.id == id) {
            self.entries.remove(pos);
            true
        } else {
            false
        }
    }

    /// Check if input matches any registered cheat code.
    /// Returns `NoMatch`, PartialMatch(id), or ExactMatch(id).
    /// Original: `DoesCheatCodeMatch` — case-insensitive substring search.
    pub fn does_cheat_code_match(&self, input: &str) -> CheatMatchResult {
        if !self.cheats_enabled || input.is_empty() {
            return CheatMatchResult::NoMatch;
        }

        let lower_input = input.to_ascii_lowercase();

        for entry in &self.entries {
            if entry.code.contains(&lower_input) {
                if lower_input.len() == entry.code.len() {
                    return CheatMatchResult::ExactMatch(entry.id);
                }
                return CheatMatchResult::PartialMatch(entry.id);
            }
        }

        CheatMatchResult::NoMatch
    }

    /// Process cheat input with enable/disable string detection.
    /// Original: `DoDefaultCheatCodeProcessing`
    pub fn do_default_cheat_code_processing(&mut self, input: &str) -> Option<u32> {
        if let CheatMatchResult::ExactMatch(id) | CheatMatchResult::PartialMatch(id) = self.does_cheat_code_match(input)
        {
            self.add_cheat_code_history_record(id, 0, 0, 0);
            return Some(id);
        }

        let trimmed = input.trim().to_ascii_lowercase();

        if !self.enable_string.is_empty() && trimmed.starts_with(&self.enable_string) {
            let rest = trimmed[self.enable_string.len()..].trim_start().to_string();
            self.cheats_enabled = true;
            let _ = rest;
            return None;
        }

        if !self.disable_string.is_empty() && trimmed.starts_with(&self.disable_string) {
            let rest = trimmed[self.disable_string.len()..].trim_start().to_string();
            self.cheats_enabled = false;
            let _ = rest;
            return None;
        }

        None
    }

    pub fn enable_cheat_code_history(&mut self, enabled: bool) {
        self.history_enabled = enabled;
    }

    pub fn clear_cheat_code_history(&mut self) {
        self.history.clear();
    }

    pub fn add_cheat_code_history_record(&mut self, cheat_id: u32, date: u32, action: u32, extra: u32) {
        if !self.history_enabled {
            return;
        }
        self.history.push(CheatCodeHistoryRecord { cheat_id, date, action, extra });
    }

    pub fn history(&self) -> &[CheatCodeHistoryRecord] {
        &self.history
    }

    /// Check if user has used a specific cheat (by counting history entries with action < 1).
    pub fn has_user_used_cheat(&self, cheat_id: u32) -> u32 {
        (self.history.iter().filter(|r| r.cheat_id == cheat_id && r.action < 1).count()).trunc::<u32>()
    }

    pub fn get_cheat_state(&self, cheat_id: u32) -> bool {
        self.enabled_states.contains(&cheat_id)
    }

    pub fn set_cheat_state(&mut self, cheat_id: u32, enabled: bool) -> bool {
        if enabled {
            self.enabled_states.insert(cheat_id);
            self.add_cheat_code_history_record(cheat_id, 0, 1, 0);
        } else {
            self.enabled_states.remove(&cheat_id);
            self.add_cheat_code_history_record(cheat_id, 0, 2, 0);
        }
        true
    }

    pub fn get_cheats_with_enabled_states(&self) -> Vec<u32> {
        self.enabled_states.iter().copied().collect()
    }

    pub fn clear_all_enabled_cheat_states(&mut self) {
        self.enabled_states.clear();
    }

    pub fn set_state_should_be_saved(&mut self, cheat_id: u32, should_save: bool) -> bool {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == cheat_id) {
            entry.should_save = should_save;
            true
        } else {
            false
        }
    }

    pub fn enable_cheat_codes(&mut self, enable: bool) -> bool {
        if enable == self.cheats_enabled {
            return false;
        }
        self.cheats_enabled = enable;
        true
    }

    pub fn get_cheat_codes_enabled(&self) -> bool {
        self.cheats_enabled
    }

    pub fn set_enable_disable_strings(&mut self, enable: &str, disable: &str) {
        self.enable_string = enable.to_ascii_lowercase();
        self.disable_string = disable.to_ascii_lowercase();
    }

    pub fn get_list_of_all_cheat_strings(&self) -> Vec<(u32, &str)> {
        self.entries.iter().map(|e| (e.id, e.code.as_str())).collect()
    }

    pub fn registered_count(&self) -> usize {
        self.entries.len()
    }

    /// Add a notification listener for a cheat ID (0 = all cheats).
    pub fn add_notification(&mut self, target_id: u32, cheat_id: u32) -> bool {
        self.notifications.entry(cheat_id).or_default().push(target_id);
        true
    }

    pub fn remove_notification(&mut self, target_id: u32, cheat_id: u32) -> bool {
        if let Some(targets) = self.notifications.get_mut(&cheat_id)
            && let Some(pos) = targets.iter().position(|&t| t == target_id)
        {
            targets.remove(pos);
            return true;
        }
        false
    }

    /// Serialize cheat state for save data.
    pub fn get_cheat_code_save_data(&self) -> Vec<u8> {
        let mut data = Vec::new();
        // History records
        for record in &self.history {
            data.extend_from_slice(&record.cheat_id.to_le_bytes());
            data.extend_from_slice(&record.date.to_le_bytes());
            data.extend_from_slice(&record.action.to_le_bytes());
            data.extend_from_slice(&record.extra.to_le_bytes());
        }
        // Enabled states
        for &id in &self.enabled_states {
            data.extend_from_slice(&id.to_le_bytes());
        }
        data
    }

    /// Deserialize cheat state from save data.
    pub fn set_cheat_code_save_data(&mut self, save_bytes: &[u8]) {
        // Simplified: in the real game this has a specific format with
        // password data, history records, and enabled states packed together.
        // For now, just clear and prepare for fresh data.
        self.history.clear();
        self.enabled_states.clear();

        let mut offset = 0;
        while offset + 16 <= save_bytes.len() {
            let cheat_id = u32::from_le_bytes([
                save_bytes[offset],
                save_bytes[offset + 1],
                save_bytes[offset + 2],
                save_bytes[offset + 3],
            ]);
            let date = u32::from_le_bytes([
                save_bytes[offset + 4],
                save_bytes[offset + 5],
                save_bytes[offset + 6],
                save_bytes[offset + 7],
            ]);
            let action = u32::from_le_bytes([
                save_bytes[offset + 8],
                save_bytes[offset + 9],
                save_bytes[offset + 10],
                save_bytes[offset + 11],
            ]);
            let extra = u32::from_le_bytes([
                save_bytes[offset + 12],
                save_bytes[offset + 13],
                save_bytes[offset + 14],
                save_bytes[offset + 15],
            ]);
            self.history.push(CheatCodeHistoryRecord { cheat_id, date, action, extra });
            offset += 16;
        }
    }

    pub fn get_cheat_code_password(&self) -> Option<&[u8]> {
        self.password_data.as_deref()
    }

    pub fn set_cheat_code_password(&mut self, password: Option<&[u8]>) {
        self.password_data = password.map(<[u8]>::to_vec);
    }
}

impl Default for CheatCodeManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
