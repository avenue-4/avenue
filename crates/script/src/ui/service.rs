//! Grammar handled by the tag executor (`ScriptTag`):
//! - `<LEGACY clsid=... iid=... prop=value ...>` creates a control as child of the current parent (top of the parent stack);
//! - `<children>` makes the last created control the parent, `</children>` pops it (the next `<children>` without a new control does nothing);
//! - `<define name="word" val=value>` replaces `word` in the per-script vocabulary (`name` must be a string; without `val` it only removes).

use std::cell::RefCell;
use std::rc::Rc;

use framework::VariantValue;
use persist::{PersistResourceManager, ResourceKey};

use super::legacy_control::LegacyControl;
use super::win::{WinHost, WinId, WinProcRef};
use crate::ids;
use crate::terp::{Param, ScriptTarget, ScriptTerp, Vocab, VocabRef};

pub type ControlRef = Rc<RefCell<LegacyControl>>;

/// Where UI script text comes from (PersistResourceManagerInterface subset).
pub trait ScriptResources {
    fn exists(&self, key: &ResourceKey) -> bool;
    /// `GetResource(key)` + stream read.
    fn load(&self, key: &ResourceKey) -> Option<Vec<u8>>;
}

impl ScriptResources for PersistResourceManager {
    fn exists(&self, key: &ResourceKey) -> bool {
        self.find_resource(key)
    }
    fn load(&self, key: &ResourceKey) -> Option<Vec<u8>> {
        self.get_resource(key).ok()
    }
}

/// ScriptableControlSet: the controls created by one script run.
///
/// The original's last `Release()` destroys the controls, and the ones that
/// own their windows remove them from their parents; here that is
/// [`ScriptableControlSet::release`] (it needs the host), so dropping a set
/// without it leaves the windows where they are.
#[derive(Default)]
pub struct ScriptableControlSet {
    controls: Vec<ControlRef>,
}

impl ScriptableControlSet {
    pub fn insert(&mut self, c: ControlRef) -> bool {
        self.controls.push(c);
        true
    }
    pub fn size(&self) -> usize {
        self.controls.len()
    }
    pub fn get_by_index(&self, i: usize) -> Option<&ControlRef> {
        self.controls.get(i)
    }
    /// `GetByID(id)`: linear search on `control->GetID()`.
    pub fn get_by_id(&self, host: &dyn WinHost, id: u32) -> Option<&ControlRef> {
        self.controls.iter().find(|c| c.borrow().id(host) == id)
    }
    pub fn get_by_id_as_win(&self, host: &dyn WinHost, id: u32) -> Option<WinId> {
        self.get_by_id(host, id).and_then(|c| c.borrow().control)
    }
    pub fn windows(&self) -> impl Iterator<Item = Option<WinId>> + '_ {
        self.controls.iter().map(|c| c.borrow().control)
    }
    /// `SetOwnControls(b)`.
    pub fn set_own_controls(&mut self, b: bool) {
        for c in &self.controls {
            c.borrow_mut().set_own_control(b);
        }
    }
    /// Final `Release()`: owned windows are removed from their parents.
    pub fn release(self, host: &mut dyn WinHost) {
        for c in self.controls {
            let c = c.borrow();
            if c.own_control
                && let Some(w) = c.control
            {
                host.remove_window(w);
            }
        }
    }
}

/// UIScriptService.
#[derive(Default)]
pub struct UIScriptService {
    inited: bool,
    terp: Option<ScriptTerp>,
    script_vocab: Option<VocabRef>,
    in_setup: bool,
    parents: Vec<ControlRef>,
    pending_parent: Option<ControlRef>,
    pushed_control_vocab: bool,
    last_tag: u32,
    control_set: Option<ScriptableControlSet>,
    current: Option<ControlRef>,
    legacy_win_proc: Option<WinProcRef>,
}

/// The tokens `TestSetup` adds to the interpreter, in order.
pub const SETUP_TOKENS_PRIVATE: [(&str, u32); 6] =
    [("_null", 0), ("_children", 1), ("_/children", 2), ("_define", 3), ("_name", 4), ("_val", 5)];
pub const SETUP_TOKENS: [(&str, u32); 9] = [
    ("none", 0),
    ("children", 1),
    ("/children", 2),
    ("define", 3),
    ("name", 4),
    ("val", 5),
    ("LEGACY", ids::CLSID_GZLEGACY_CONTROL),
    ("comic9", 18),
    ("comic10", 19),
];

/// Tag ids handled by `ScriptTag` when no control is pending.
pub const TAG_CHILDREN: u32 = 1;
pub const TAG_END_CHILDREN: u32 = 2;
pub const TAG_DEFINE: u32 = 3;
pub const PARM_NAME: u32 = 4;
pub const PARM_VAL: u32 = 5;

/// `AtoUint32HexA(sprintf("0x%.4u%.4u", w, h))`.
pub fn resolution_group(width: u32, height: u32) -> u32 {
    ato_uint32_hex(format!("0x{width:04}{height:04}").as_bytes())
}

/// Parses a hex `u32`: skips leading whitespace, an optional `0x`/`0X`, then reads at most 8 hex digits, stopping at the first other character. A 5-digit width therefore keeps the first 8 digits, not the low 32 bits.
pub fn ato_uint32_hex(s: &[u8]) -> u32 {
    let mut i = 0;
    while i < s.len() && (s[i] == b' ' || (9..=13).contains(&s[i])) {
        i += 1;
    }
    if s.get(i) == Some(&b'0') && s.get(i + 1).map(|c| c | 0x20) == Some(b'x') {
        i += 2;
    }
    let mut v = 0u32;
    for &c in s.iter().skip(i).take(8) {
        let d = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => break,
        };
        v = v.wrapping_shl(4) | u32::from(d);
    }
    v
}

impl UIScriptService {
    pub fn new() -> Self {
        Self::default()
    }

    /// SystemService(1513451029, -3000000).
    pub const SERVICE_ID: u32 = ids::SID_GZUISCRIPT_SERVICE;
    pub const PRIORITY: i32 = ids::UI_SCRIPT_SERVICE_PRIORITY;

    pub fn init(&mut self) -> bool {
        self.inited = true;
        true
    }

    pub fn shutdown(&mut self) -> bool {
        if !self.inited {
            return true;
        }
        self.terp = None;
        self.control_set = None;
        self.current = None;
        while self.pop_parent() {}
        self.inited = false;
        true
    }

    /// `TestSetup()`: create the interpreter lazily and add the tokens.
    fn test_setup(&mut self) -> bool {
        if self.terp.is_some() {
            return true;
        }
        let mut t = ScriptTerp::new();
        for (w, v) in SETUP_TOKENS_PRIVATE {
            t.add_token_u32(w, v);
        }
        self.in_setup = true;
        for (w, v) in SETUP_TOKENS {
            t.add_token_u32(w, v);
        }
        self.in_setup = false;
        self.terp = Some(t);
        true
    }

    /// `GetScriptInterpreter()`.
    pub fn script_interpreter(&mut self) -> &mut ScriptTerp {
        self.test_setup();
        self.terp.as_mut().expect("set up")
    }

    fn push_parent(&mut self) -> bool {
        if let Some(p) = self.pending_parent.take() {
            self.parents.push(p);
        }
        true
    }

    fn pop_parent(&mut self) -> bool {
        self.parents.pop().is_some()
    }

    fn top_parent_win(&self) -> Option<WinId> {
        self.parents.last().and_then(|p| p.borrow().control)
    }

    /// `SetLegacyParent(win)`: a legacy control wrapping `win` becomes the root parent.
    pub fn set_legacy_parent(&mut self, win: Option<WinId>) -> bool {
        let mut c = LegacyControl::new();
        c.force_control(win);
        self.pending_parent = Some(Rc::new(RefCell::new(c)));
        self.push_parent();
        true
    }

    /// `SetLegacyWinProc(proc)`.
    pub fn set_legacy_win_proc(&mut self, p: Option<WinProcRef>) {
        self.legacy_win_proc = p;
    }

    fn run(
        &mut self,
        host: &mut dyn WinHost,
        f: impl FnOnce(&mut ScriptTerp, &mut dyn ScriptTarget) -> bool,
    ) -> Option<ScriptableControlSet> {
        if self.test_setup() {
            let mut terp = self.terp.take().expect("set up");
            {
                let mut target = Target { svc: self, host };
                f(&mut terp, &mut target);
            }
            self.terp = Some(terp);
        }
        self.control_set.take()
    }

    /// `ExecuteScriptString(str)` -> the control set (ownership to the caller).
    pub fn execute_script_string(&mut self, host: &mut dyn WinHost, text: &str) -> Option<ScriptableControlSet> {
        self.run(host, |t, tg| t.execute_script_string(tg, text))
    }

    /// `ExecuteScriptFile(path)`.
    pub fn execute_script_file(&mut self, host: &mut dyn WinHost, path: &str) -> Option<ScriptableControlSet> {
        self.run(host, |t, tg| t.execute_script_file(tg, path))
    }

    /// `ExecuteScriptResource(key)` - the .dat resource is raw text.
    pub fn execute_script_resource(
        &mut self,
        host: &mut dyn WinHost,
        res: &dyn ScriptResources,
        key: &ResourceKey,
    ) -> Option<ScriptableControlSet> {
        let bytes = res.load(key);
        self.run(host, |t, tg| match bytes {
            Some(b) => t.execute_script(tg, &b),
            None => false,
        })
    }

    /// The key `CreateWindowFromScript` actually loads: the group is replaced
    /// by the screen-resolution group when the window manager exists and that
    /// resource exists.
    pub fn resolve_script_key(&self, host: &dyn WinHost, res: &dyn ScriptResources, key: &ResourceKey) -> ResourceKey {
        let mut k = *key;
        if let Some((w, h)) = host.screen_size() {
            k.group_id = resolution_group(w, h);
            if !res.exists(&k) {
                k.group_id = key.group_id;
            }
        }
        k
    }

    /// `CreateWindowFromScript(key, parent, id)`.
    pub fn create_window_from_script(
        &mut self,
        host: &mut dyn WinHost,
        res: &dyn ScriptResources,
        key: &ResourceKey,
        parent: Option<WinId>,
        id: u32,
    ) -> Option<WinId> {
        let k = self.resolve_script_key(host, res, key);
        self.set_legacy_parent(parent);
        let mut set = self.execute_script_resource(host, res, &k)?;
        let w = set.get_by_id_as_win(host, id);
        set.set_own_controls(false);
        set.release(host);
        w
    }
}

/// The script target the service hands to its interpreter.
struct Target<'a> {
    svc: &'a mut UIScriptService,
    host: &'a mut dyn WinHost,
}

impl ScriptTarget for Target<'_> {
    fn script_begin(&mut self, terp: &mut ScriptTerp) {
        if !self.svc.in_setup {
            let v = Vocab::new_ref();
            terp.push_vocabulary(v.clone());
            self.svc.script_vocab = Some(v);
        }
        self.svc.control_set = Some(ScriptableControlSet::default());
    }

    fn script_end(&mut self, terp: &mut ScriptTerp, ok: bool) {
        let s = &mut *self.svc;
        if !ok {
            // f90->Release(): the set dies with its controls, and each control
            // that owns its window (SetParameters set f38) removes it from its
            // parent (~LegacyControl).
            if let Some(set) = s.control_set.take() {
                set.release(self.host);
            }
            s.current = None;
            if s.pushed_control_vocab {
                terp.pop_vocabulary();
                s.pushed_control_vocab = false;
            }
        }
        if s.in_setup {
            return;
        }
        terp.pop_vocabulary();
        s.script_vocab = None;
        while s.pop_parent() {}
        s.pending_parent = None;
    }

    fn begin_execute_tag(&mut self, terp: &mut ScriptTerp, tag: u32) -> bool {
        let s = &mut *self.svc;
        s.last_tag = tag;
        s.current = None;
        // COM()->GetClassObject(tagId, ScriptableControl): only LEGACY exists.
        if tag != ids::CLSID_GZLEGACY_CONTROL {
            return false;
        }
        let mut c = LegacyControl::new();
        c.use_win_proc(s.legacy_win_proc);
        c.set_parent(s.top_parent_win());
        let vocab = c.control_vocabulary();
        let c = Rc::new(RefCell::new(c));
        s.current = Some(c.clone());
        s.pending_parent = Some(c);
        terp.push_vocabulary(vocab);
        s.pushed_control_vocab = true;
        true
    }

    fn end_execute_tag(&mut self, terp: &mut ScriptTerp, _tag: u32) -> bool {
        if self.svc.pushed_control_vocab {
            terp.pop_vocabulary();
            self.svc.pushed_control_vocab = false;
        }
        true
    }

    /// `ScriptTag(terp, tag, params)` (tag executor).
    fn execute_tag(&mut self, terp: &mut ScriptTerp, tag: u32, params: &[Param]) -> bool {
        let s = &mut *self.svc;
        if s.current.is_some()
            && let Some(set) = s.control_set.as_mut()
        {
            let c = s.current.take().expect("checked");
            c.borrow_mut().set_parameters(self.host, params);
            set.insert(c);
            return true;
        }
        match tag {
            TAG_DEFINE => {
                let mut name = None;
                let mut val = None;
                for (id, v) in params {
                    match *id {
                        PARM_NAME => name = v.clone(),
                        PARM_VAL => val = v.clone(),
                        _ => {}
                    }
                }
                if let Some(VariantValue::String(n)) = name {
                    terp.remove_token(&n);
                    if let Some(v) = val {
                        terp.add_token(&n, v);
                    }
                }
                true
            }
            TAG_CHILDREN => {
                if s.pending_parent.is_some() {
                    s.push_parent();
                }
                true
            }
            TAG_END_CHILDREN => {
                s.pop_parent();
                s.pending_parent = s.parents.last().cloned();
                true
            }
            _ => false,
        }
    }
}
