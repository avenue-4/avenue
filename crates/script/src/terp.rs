//! Interpreter for `<TAG parm=value ...>` tags used by the legacy UI scripts.
//! The three target interfaces that the script target exposes are folded into one [`ScriptTarget`] trait with no-op default methods. The target is passed to each `execute_*` call rather than stored by the interpreter.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use framework::VariantValue;
use framework::cast::*;

/// Case-insensitive key ordered like `strcasecmp` (ASCII `tolower`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct NoCase(Vec<u8>);

impl NoCase {
    fn new(s: &str) -> Self {
        NoCase(s.bytes().map(|b| b.to_ascii_lowercase()).collect())
    }
}

/// ScriptVocab: case-insensitive word -> variant map.
#[derive(Clone, Debug, Default)]
pub struct Vocab {
    map: BTreeMap<NoCase, VariantValue>,
}

pub type VocabRef = Rc<RefCell<Vocab>>;

impl Vocab {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn new_ref() -> VocabRef {
        Rc::new(RefCell::new(Self::new()))
    }
    /// `AddTranslation(name, u32)` - fails on an existing word.
    pub fn add_translation_u32(&mut self, name: &str, value: u32) -> bool {
        self.add_translation(name, VariantValue::Uint32(value))
    }
    /// `AddTranslation(name, variant)` - fails on an existing word.
    pub fn add_translation(&mut self, name: &str, value: VariantValue) -> bool {
        let k = NoCase::new(name);
        if self.map.contains_key(&k) {
            return false;
        }
        self.map.insert(k, value);
        true
    }
    pub fn remove_translation(&mut self, name: &str) -> bool {
        self.map.remove(&NoCase::new(name)).is_some()
    }
    pub fn get_translation(&self, name: &str) -> Option<VariantValue> {
        self.map.get(&NoCase::new(name)).cloned()
    }
    pub fn clear(&mut self) {
        self.map.clear();
    }
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// A tag parameter: `(parm id, value)`; the value is `None` for a bare
/// parameter name without `=value`.
pub type Param = (u32, Option<VariantValue>);

/// The callbacks of ScriptTarget / tag target / tag executor.
pub trait ScriptTarget {
    /// `ScriptBegin(terp)`.
    fn script_begin(&mut self, _terp: &mut ScriptTerp) {}
    /// `ScriptEnd(terp, ok)`.
    fn script_end(&mut self, _terp: &mut ScriptTerp, _ok: bool) {}
    /// `ScriptLiteral(terp, text)` - text outside tags.
    fn script_literal(&mut self, _terp: &mut ScriptTerp, _text: &str) {}
    /// `BeginExecuteTag(terp, tagId)`.
    fn begin_execute_tag(&mut self, _terp: &mut ScriptTerp, _tag: u32) -> bool {
        true
    }
    /// `EndExecuteTag(terp, tagId)`.
    fn end_execute_tag(&mut self, _terp: &mut ScriptTerp, _tag: u32) -> bool {
        true
    }
    /// `ApplyProperty(terp, parmId, value)`.
    fn apply_property(&mut self, _terp: &mut ScriptTerp, _parm: u32, _value: Option<&VariantValue>) -> bool {
        true
    }
    /// `ExecuteTag(terp, tagId, params)`.
    fn execute_tag(&mut self, _terp: &mut ScriptTerp, _tag: u32, _params: &[Param]) -> bool {
        true
    }
}

/// Token types of `GetToken`.
const T_STRING: u8 = 0;
const T_WORD: u8 = 1;
const T_LT: u8 = 2;
const T_GT: u8 = 3;
const T_EQ: u8 = 4;

/// Word terminators: `NUL \t \n \r space " < = >` (mask `0x7000000500002601`).
#[inline]
fn is_word_end(c: u8) -> bool {
    c < 64 && (0x7000_0005_0000_2601u64 >> c) & 1 != 0
}

fn bytes_to_string(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// `ConvertToUintPtrA`: `0x`/`0X` prefix -> hex; else hex as soon as an
/// `A-F/a-f` appears before the first non-digit; otherwise decimal.
pub fn convert_to_uint_ptr(s: &[u8]) -> u64 {
    av_core::cstr::convert_to_uint_ptr(s)
}

/// ScriptTerp.
pub struct ScriptTerp {
    vocabs: Vec<VocabRef>,
    state: i32,
    pos: usize,
    in_tag: bool,
    tag_id: u32,
    has_parm: bool,
    parm_id: u32,
    pending: Option<VariantValue>,
    params: Vec<Param>,
    context: Option<VariantValue>,
    /// Diagnostics (not in the original): tag / parameter words the
    /// vocabulary could not resolve (states 6 and 7), in order.
    pub unknown_tags: Vec<String>,
    pub unknown_parms: Vec<String>,
}

impl Default for ScriptTerp {
    fn default() -> Self {
        Self::new()
    }
}

impl ScriptTerp {
    /// The constructor pushes one default vocabulary.
    pub fn new() -> Self {
        Self {
            vocabs: vec![Vocab::new_ref()],
            state: 0,
            pos: 0,
            in_tag: false,
            tag_id: 0,
            has_parm: false,
            parm_id: 0,
            pending: None,
            params: Vec::new(),
            context: None,
            unknown_tags: Vec::new(),
            unknown_parms: Vec::new(),
        }
    }

    pub fn set_context(&mut self, v: Option<VariantValue>) {
        self.context = v;
    }
    pub fn context(&self) -> Option<&VariantValue> {
        self.context.as_ref()
    }

    fn top(&self) -> &VocabRef {
        self.vocabs.last().expect("never below 1")
    }
    /// `AddToken(name, u32)` - on the top vocabulary.
    pub fn add_token_u32(&mut self, name: &str, v: u32) -> bool {
        self.top().borrow_mut().add_translation_u32(name, v)
    }
    /// `AddToken(name, variant)` - on the top vocabulary.
    pub fn add_token(&mut self, name: &str, v: VariantValue) -> bool {
        self.top().borrow_mut().add_translation(name, v)
    }
    /// `RemoveToken(name)` - on the top vocabulary.
    pub fn remove_token(&mut self, name: &str) -> bool {
        self.top().borrow_mut().remove_translation(name)
    }
    /// `RemoveAllTokens()` - clears the top vocabulary.
    pub fn remove_all_tokens(&mut self) {
        self.top().borrow_mut().clear();
    }
    pub fn push_vocabulary(&mut self, v: VocabRef) -> bool {
        self.vocabs.push(v);
        true
    }
    /// `PopVocabulary()` - never pops the last one.
    pub fn pop_vocabulary(&mut self) -> bool {
        if self.vocabs.len() >= 2 {
            self.vocabs.pop();
            true
        } else {
            false
        }
    }
    pub fn vocabulary_depth(&self) -> usize {
        self.vocabs.len()
    }

    /// `GetLocalTranslation(word)`: vocabulary stack, top-down.
    pub fn get_local_translation(&self, word: &str) -> Option<VariantValue> {
        self.vocabs.iter().rev().find_map(|v| v.borrow().get_translation(word))
    }

    /// `GetUint32(word)`: a vocabulary hit must be a uint32 variant (type 6);
    /// otherwise a word starting with a digit goes through `ConvertToUintPtrA`.
    pub fn get_uint32(&self, word: &[u8]) -> Option<u32> {
        match self.get_local_translation(&bytes_to_string(word)) {
            Some(VariantValue::Uint32(v)) => Some(v),
            Some(_) => None,
            None => {
                let c = *word.first()?;
                if c.is_ascii_digit() { Some(convert_to_uint_ptr(word).trunc::<u32>()) } else { None }
            }
        }
    }

    /// `ExecuteScriptString(str)`.
    pub fn execute_script_string(&mut self, target: &mut dyn ScriptTarget, text: &str) -> bool {
        self.execute_script(target, text.as_bytes())
    }

    /// Runs the script at `path`. Returns false without running anything if the file does not exist, cannot be opened, or is empty, and the begin/end hooks are not invoked in that case.
    /// Otherwise the whole file, NUL-terminated, is passed to `ExecuteScript`.
    pub fn execute_script_file(&mut self, target: &mut dyn ScriptTarget, path: &str) -> bool {
        match std::fs::read(path) {
            Ok(b) if !b.is_empty() => self.execute_script(target, &b),
            _ => false,
        }
    }

    /// `GetToken(&str, &type, inText)`.
    fn get_token(&mut self, t: &[u8], in_text: bool) -> Option<(u8, Vec<u8>)> {
        let at = |i: usize| t.get(i).copied().unwrap_or(0);
        if in_text {
            let c = at(self.pos);
            if c != 0 && c != b'<' {
                let start = self.pos;
                while at(self.pos) != 0 && at(self.pos) != b'<' {
                    self.pos += 1;
                }
                return Some((T_STRING, t[start..self.pos].to_vec()));
            }
        }
        loop {
            let c = at(self.pos);
            match c {
                b'\t' | b'\n' | b'\r' | b' ' => self.pos += 1,
                0 => return None,
                b'<' => {
                    self.pos += 1;
                    return Some((T_LT, b"<".to_vec()));
                }
                b'>' => {
                    self.pos += 1;
                    return Some((T_GT, b">".to_vec()));
                }
                b'=' => {
                    self.pos += 1;
                    return Some((T_EQ, b"=".to_vec()));
                }
                b'"' => {
                    self.pos += 1;
                    if at(self.pos) == 0 {
                        return None;
                    }
                    let start = self.pos;
                    while at(self.pos) != 0 && at(self.pos) != b'"' {
                        self.pos += 1;
                    }
                    let s = t[start..self.pos].to_vec();
                    if at(self.pos) == b'"' {
                        self.pos += 1;
                    }
                    return Some((T_STRING, s));
                }
                _ => {
                    let start = self.pos;
                    self.pos += 1;
                    while !is_word_end(at(self.pos)) {
                        self.pos += 1;
                    }
                    return Some((T_WORD, t[start..self.pos].to_vec()));
                }
            }
        }
    }

    fn clear_params(&mut self) {
        self.params.clear();
        self.pending = None;
    }

    fn parse_open_tag(&mut self, target: &mut dyn ScriptTarget, word: &[u8]) -> bool {
        let Some(id) = self.get_uint32(word) else {
            self.unknown_tags.push(bytes_to_string(word));
            return false;
        };
        self.tag_id = id;
        self.in_tag = true;
        target.begin_execute_tag(self, id);
        self.clear_params();
        true
    }

    fn parse_flush_last_parm(&mut self, target: &mut dyn ScriptTarget) {
        if !self.has_parm {
            return;
        }
        let id = self.parm_id;
        let v = self.pending.take();
        self.params.push((id, v.clone()));
        target.apply_property(self, id, v.as_ref());
        self.has_parm = false;
    }

    fn parse_close_tag(&mut self, target: &mut dyn ScriptTarget) {
        if !self.in_tag {
            return;
        }
        let tag = self.tag_id;
        target.end_execute_tag(self, tag);
        let params = std::mem::take(&mut self.params);
        target.execute_tag(self, tag, &params);
        self.params = params;
        self.in_tag = false;
    }

    fn parse_parm_value(&mut self, word: &[u8]) {
        if let Some(v) = self.get_local_translation(&bytes_to_string(word)) {
            self.pending = Some(v);
            return;
        }
        self.pending = Some(match self.get_uint32(word) {
            Some(u) => VariantValue::Uint32(u),
            None => VariantValue::String(bytes_to_string(word)),
        });
    }

    /// The `parm name` step shared by states 3/4/7 (`L10054ee9d`).
    fn parm_name(&mut self, word: &[u8]) {
        if let Some(id) = self.get_uint32(word) {
            self.parm_id = id;
            self.has_parm = true;
            self.state = 4;
        } else {
            self.unknown_parms.push(bytes_to_string(word));
            self.state = 7;
        }
    }

    /// `ExecuteScript()` - the tokenizer-driven state machine.
    pub fn execute_script(&mut self, target: &mut dyn ScriptTarget, text: &[u8]) -> bool {
        if self.state != 0 {
            return false;
        }
        // the original works on a NUL-terminated copy
        let text = match text.iter().position(|&c| c == 0) {
            Some(n) => &text[..n],
            None => text,
        };
        self.pos = 0;
        self.state = 1;
        self.in_tag = false;
        target.script_begin(self);
        let mut tok = self.get_token(text, self.state == 1);
        while let Some((ty, s)) = tok {
            match self.state {
                1 => match ty {
                    T_STRING | T_WORD => target.script_literal(self, &bytes_to_string(&s)),
                    T_LT => self.state = 2,
                    _ => self.state = 10,
                },
                2 => match ty {
                    T_WORD => self.state = if self.parse_open_tag(target, &s) { 3 } else { 6 },
                    T_GT => self.state = 1,
                    _ => self.state = 10,
                },
                3 => match ty {
                    T_WORD => {
                        self.parse_flush_last_parm(target);
                        self.parm_name(&s);
                    }
                    T_GT => {
                        self.parse_flush_last_parm(target);
                        self.parse_close_tag(target);
                        self.state = 1;
                    }
                    _ => self.state = 10,
                },
                4 => match ty {
                    T_WORD => {
                        self.parse_flush_last_parm(target);
                        self.parm_name(&s);
                    }
                    T_EQ => self.state = 5,
                    T_GT => {
                        self.parse_flush_last_parm(target);
                        self.parse_close_tag(target);
                        self.state = 1;
                    }
                    _ => self.state = 10,
                },
                5 => match ty {
                    T_WORD => {
                        self.parse_parm_value(&s);
                        self.state = 3;
                    }
                    T_STRING => {
                        self.pending = Some(VariantValue::String(bytes_to_string(&s)));
                        self.state = 3;
                    }
                    _ => self.state = 10,
                },
                7 => match ty {
                    T_EQ => self.state = 8,
                    T_GT => {
                        self.parse_close_tag(target);
                        self.state = 1;
                    }
                    T_WORD => self.parm_name(&s),
                    _ => self.state = 10,
                },
                8 => self.state = if ty < 2 { 3 } else { 10 },
                6 => {
                    if ty == T_GT {
                        self.state = 1;
                    }
                }
                9 | 10 => break,
                _ => {}
            }
            tok = self.get_token(text, self.state == 1);
        }
        let failed = self.state == 10;
        self.pos = 0;
        self.clear_params();
        target.script_end(self, !failed);
        self.state = 0;
        !failed
    }
}

#[cfg(test)]
mod tests;
