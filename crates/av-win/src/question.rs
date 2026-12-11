//! Questions the game asks the player, for a front end that shows them instead of the game's own dialogs.
//!
//! While a front end hosts the questions ([`set_hosted`]), the places that would build a dialog window and run it
//! modally describe the dialog as a [`Question`] and hand it to [`WindowManager::ask`](crate::WindowManager::ask) instead: no
//! window is created, the window manager's modal loop keeps running frames, and the front end reads the open
//! question ([`open`]) and answers it ([`answer`], [`escape`]) with the code the dialog's own button would have ended
//! the modal with. The caller then goes on exactly as after the dialog.
//!
//! A question comes from a message box's text, caption and style ([`Question::message_box`]) or from a dialog's UI
//! script described without windows ([`Layout`], [`Question::from_layout`]).

use std::cell::{Cell, RefCell};

use crate::controls::r#gen::ID_CLOSE;
use crate::controls::msg_box::{self, button};

#[cfg(feature = "script")]
pub mod described;

/// One answer: the button's label and the code the modal ends with when it is pressed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub label: String,
    pub code: u32,
}

/// The dialog's check box: its id, its label and whether it starts checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub id: u32,
    pub label: String,
    pub checked: bool,
}

/// A question as the player sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Question {
    pub title: String,
    pub text: String,
    /// The answers in the dialog's order: left to right, top to bottom, the affirmative one first.
    pub answers: Vec<Answer>,
    pub check: Option<Check>,
    /// The code Escape ends the question with, when the dialog has one.
    pub escape: Option<u32>,
    /// The advisor who asks (an advisor's pop-up), by the advisor's id.
    pub advisor: Option<i32>,
}

/// How a question was answered: the code and the check box's state at that moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply {
    pub code: u32,
    pub checked: bool,
}

/// The kinds of controls a question is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    /// A static text.
    Text,
    /// A push button: an answer.
    Button,
    /// A check box.
    Check,
}

/// One control of a dialog's layout, at its area in the dialog (left, top, right, bottom).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub kind: ItemKind,
    pub id: u32,
    pub caption: String,
    pub area: [i32; 4],
}

/// A dialog as its UI script lays it out, without any window: the controls a question is made of, shown and
/// enabled, and whether the dialog closes on Escape.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub caption: String,
    pub default_keys: bool,
    pub items: Vec<Item>,
}

impl Layout {
    /// Sets the caption of the control with `id`, as a dialog's caller fills a text or relabels a button.
    pub fn set_caption(&mut self, id: u32, caption: &str) {
        for item in self.items.iter_mut().filter(|i| i.id == id) {
            caption.clone_into(&mut item.caption);
        }
    }
}

/// The longest first line a dialog without a caption shows as its title.
const TITLE_CHARS: usize = 60;

impl Question {
    /// The window manager's message box: the message, the caption as the title and the buttons of the style (the
    /// low 16 bits): OK; OK, Cancel; Retry, Cancel; Yes, No; Yes, No, Cancel; Abort, Retry, Ignore. Escape gives
    /// Cancel whatever the style, as the message box does. `None` for a style the message box cannot lay out.
    #[must_use]
    pub fn message_box(text: &str, caption: &str, style: u32) -> Option<Question> {
        let ids: &[u32] = match style & 0xffff {
            msg_box::style::OK => &[button::OK],
            msg_box::style::OK_CANCEL => &[button::OK, button::CANCEL],
            msg_box::style::RETRY_CANCEL => &[button::RETRY, button::CANCEL],
            msg_box::style::YES_NO => &[button::YES, button::NO],
            msg_box::style::YES_NO_CANCEL => &[button::YES, button::NO, button::CANCEL],
            msg_box::style::ABORT_RETRY_IGNORE => &[button::ABORT, button::RETRY, button::IGNORE],
            _ => return None,
        };
        let answers = ids
            .iter()
            .map(|&code| Answer { label: msg_box::default_caption(code).unwrap_or_default().to_owned(), code })
            .collect();
        Some(Question {
            title: caption.trim().to_owned(),
            text: text.trim().to_owned(),
            answers,
            escape: Some(button::CANCEL),
            ..Question::default()
        })
    }

    /// The question a dialog's layout asks:
    /// - the answers are its push buttons with a caption, top to bottom and left to right, each answering with its
    ///   id (the code the game's dialogs end their modal with);
    /// - the check box is labelled by its own caption or, without one, by the text beside it on its row;
    /// - the title is the dialog's caption or, without one, a short first text over more text; the other texts,
    ///   top to bottom, are the message;
    /// - Escape answers with the close code when the dialog closes on Escape, else with the only answer when there
    ///   is just one.
    #[must_use]
    pub fn from_layout(layout: &Layout) -> Question {
        let by_place = |a: &&Item, b: &&Item| (a.area[1] / 8, a.area[0]).cmp(&(b.area[1] / 8, b.area[0]));
        let check_item = layout.items.iter().find(|i| i.kind == ItemKind::Check);
        let label_item = check_item.filter(|c| c.caption.trim().is_empty()).and_then(|c| label_of(c, &layout.items));
        let check = check_item.map(|c| Check {
            id: c.id,
            label: label_item.map_or_else(|| c.caption.trim().to_owned(), |l| l.caption.trim().to_owned()),
            checked: false,
        });
        let mut texts: Vec<&Item> = layout
            .items
            .iter()
            .filter(|i| i.kind == ItemKind::Text && !i.caption.trim().is_empty())
            .filter(|i| !label_item.is_some_and(|l| std::ptr::eq(*i, l)))
            .collect();
        texts.sort_by(by_place);
        let mut lines: Vec<String> = texts.iter().map(|i| i.caption.trim().to_owned()).collect();
        let mut title = layout.caption.trim().to_owned();
        if title.is_empty() && lines.len() > 1 && lines[0].chars().count() <= TITLE_CHARS {
            title = lines.remove(0);
        }
        let mut buttons: Vec<&Item> =
            layout.items.iter().filter(|i| i.kind == ItemKind::Button && !i.caption.trim().is_empty()).collect();
        buttons.sort_by(by_place);
        let answers: Vec<Answer> =
            buttons.iter().map(|b| Answer { label: b.caption.trim().to_owned(), code: b.id }).collect();
        let escape = if layout.default_keys {
            Some(ID_CLOSE)
        } else if let [only] = answers.as_slice() {
            Some(only.code)
        } else {
            None
        };
        Question { title, text: lines.join("\n"), answers, check, escape, advisor: None }
    }

    /// The answer with `code`, if the question has one.
    #[must_use]
    pub fn answer_with(&self, code: u32) -> Option<&Answer> {
        self.answers.iter().find(|a| a.code == code)
    }
}

/// The text that labels a check box without a caption: the nearest text to its right that shares its row.
fn label_of<'a>(check: &Item, items: &'a [Item]) -> Option<&'a Item> {
    let [_, top, right, bottom] = check.area;
    items
        .iter()
        .filter(|i| i.kind == ItemKind::Text && !i.caption.trim().is_empty())
        .filter(|i| i.area[0] >= right - 2 && i.area[1] < bottom && i.area[3] > top)
        .min_by_key(|i| i.area[0])
}

// ---- The open questions ------------------------------------------------------------------------------------------

/// A question being asked.
struct Asked {
    serial: u64,
    question: Question,
    checked: bool,
    reply: Option<u32>,
}

thread_local! {
    static HOSTED: Cell<bool> = const { Cell::new(false) };
    static ASKED: RefCell<Vec<Asked>> = const { RefCell::new(Vec::new()) };
    static SERIAL: Cell<u64> = const { Cell::new(0) };
}

/// Makes a front end the host of the game's questions (or gives them back to the game's dialogs).
pub fn set_hosted(on: bool) {
    HOSTED.set(on);
}

/// Whether a front end hosts the game's questions: the game then asks them through
/// [`WindowManager::ask`](crate::WindowManager::ask) instead of creating its dialogs.
#[must_use]
pub fn hosted() -> bool {
    HOSTED.get()
}

/// The question waiting for an answer, as the front end shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenQuestion {
    /// Tells one question from the next, even when both ask the same.
    pub serial: u64,
    pub question: Question,
    /// The check box's state now.
    pub checked: bool,
}

/// The innermost question still waiting for its answer.
#[must_use]
pub fn open() -> Option<OpenQuestion> {
    ASKED.with_borrow(|asked| {
        asked.iter().rev().find(|a| a.reply.is_none()).map(|a| OpenQuestion {
            serial: a.serial,
            question: a.question.clone(),
            checked: a.checked,
        })
    })
}

/// Whether a question is being asked: like a modal dialog, it holds the game's input until it is answered.
#[must_use]
pub fn is_open() -> bool {
    ASKED.with_borrow(|asked| !asked.is_empty())
}

/// Answers the question `serial` with `code`. False when that question is not waiting for an answer.
pub fn answer(serial: u64, code: u32) -> bool {
    ASKED.with_borrow_mut(|asked| match asked.iter_mut().find(|a| a.serial == serial && a.reply.is_none()) {
        Some(a) => {
            a.reply = Some(code);
            true
        }
        None => false,
    })
}

/// Answers the question `serial` the way Escape does. False when it has no such answer or is not waiting.
pub fn escape(serial: u64) -> bool {
    let code = ASKED.with_borrow(|asked| asked.iter().find(|a| a.serial == serial).and_then(|a| a.question.escape));
    code.is_some_and(|code| answer(serial, code))
}

/// Checks or clears the check box of the question `serial`. False when it has none or is not waiting.
pub fn set_checked(serial: u64, on: bool) -> bool {
    ASKED.with_borrow_mut(|asked| {
        match asked.iter_mut().find(|a| a.serial == serial && a.reply.is_none() && a.question.check.is_some()) {
            Some(a) => {
                a.checked = on;
                true
            }
            None => false,
        }
    })
}

/// Ends every question still waiting, each with its escape code, or `code` when it has none (an automated quit
/// ends the modal dialogs the same way). Returns how many were ended.
pub fn end_all(code: u32) -> usize {
    ASKED.with_borrow_mut(|asked| {
        let mut ended = 0;
        for a in asked.iter_mut().filter(|a| a.reply.is_none()) {
            a.reply = Some(a.question.escape.unwrap_or(code));
            ended += 1;
        }
        ended
    })
}

/// Opens a question; returns its serial.
pub(crate) fn push(question: Question) -> u64 {
    let serial = SERIAL.get().wrapping_add(1);
    SERIAL.set(serial);
    let checked = question.check.as_ref().is_some_and(|c| c.checked);
    ASKED.with_borrow_mut(|asked| asked.push(Asked { serial, question, checked, reply: None }));
    serial
}

/// The reply to the question `serial` once it was answered; the question is closed then.
pub(crate) fn take_reply(serial: u64) -> Option<Reply> {
    ASKED.with_borrow_mut(|asked| {
        let at = asked.iter().position(|a| a.serial == serial && a.reply.is_some())?;
        let a = asked.remove(at);
        a.reply.map(|code| Reply { code, checked: a.checked })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(kind: ItemKind, id: u32, caption: &str, area: [i32; 4]) -> Item {
        Item { kind, id, caption: caption.to_owned(), area }
    }

    fn labels(q: &Question) -> Vec<(&str, u32)> {
        q.answers.iter().map(|a| (a.label.as_str(), a.code)).collect()
    }

    /// The message box lays out the buttons of its style, the affirmative one first, and ends its modal with the
    /// pressed button's id; Escape gives Cancel in every style, and a style above five cannot be laid out.
    #[test]
    fn a_message_box_style_gives_its_buttons() {
        let q = Question::message_box(" Save the city? ", "City", msg_box::style::YES_NO_CANCEL).unwrap();
        assert_eq!((q.title.as_str(), q.text.as_str()), ("City", "Save the city?"));
        assert_eq!(labels(&q), [("Yes", button::YES), ("No", button::NO), ("Cancel", button::CANCEL)]);
        assert_eq!(q.escape, Some(button::CANCEL));
        let ok = Question::message_box("Done.", "", 0x1_0000).unwrap();
        assert_eq!(labels(&ok), [("OK", button::OK)], "only the low 16 bits are the style");
        assert_eq!(ok.escape, Some(button::CANCEL), "Escape gives Cancel even without a Cancel button");
        assert_eq!(
            labels(&Question::message_box("", "", msg_box::style::ABORT_RETRY_IGNORE).unwrap()),
            [("Abort", button::ABORT), ("Retry", button::RETRY), ("Ignore", button::IGNORE)]
        );
        assert_eq!(labels(&Question::message_box("", "", msg_box::style::YES_NO).unwrap())[1], ("No", button::NO));
        assert!(Question::message_box("", "", 6).is_none());
    }

    /// The edge reconciliation prompt: a long message, a check box without a caption beside its label, and two
    /// buttons. Its script closes it on Escape, which ends the modal with the close code.
    #[test]
    fn the_reconcile_prompt_becomes_a_question_with_a_check_box() {
        let layout = Layout {
            caption: String::new(),
            default_keys: true,
            items: vec![
                item(ItemKind::Text, 1, "The edges of your city are at different altitudes.", [19, 23, 339, 88]),
                item(ItemKind::Text, 0, "Don't prompt me about this again.", [46, 89, 338, 141]),
                item(ItemKind::Check, 7, "", [27, 91, 43, 107]),
                item(ItemKind::Button, 20, "Cancel", [199, 144, 349, 174]),
                item(ItemKind::Button, 10, "Reconcile Now", [9, 144, 189, 174]),
            ],
        };
        let q = Question::from_layout(&layout);
        assert_eq!(q.title, "");
        assert_eq!(q.text, "The edges of your city are at different altitudes.");
        assert_eq!(q.check, Some(Check { id: 7, label: "Don't prompt me about this again.".into(), checked: false }));
        assert_eq!(labels(&q), [("Reconcile Now", 10), ("Cancel", 20)]);
        assert_eq!(q.escape, Some(ID_CLOSE));
    }

    /// A generic dialog's caller fills its title and message by id; a short first text over more text is the
    /// title. Without Escape in its script and with two answers, Escape answers nothing; with one, that one.
    #[test]
    fn a_scripted_dialog_takes_its_callers_texts() {
        let mut layout = Layout {
            caption: String::new(),
            default_keys: false,
            items: vec![
                item(ItemKind::Text, 1, "", [14, 7, 284, 33]),
                item(ItemKind::Text, 2, "", [18, 35, 346, 151]),
                item(ItemKind::Button, 3, "Accept", [11, 154, 141, 184]),
                item(ItemKind::Button, 4, "Cancel", [222, 154, 352, 184]),
            ],
        };
        layout.set_caption(1, "Delete region?");
        layout.set_caption(2, "The region and its cities will be deleted.");
        let q = Question::from_layout(&layout);
        assert_eq!(q.title, "Delete region?");
        assert_eq!(q.text, "The region and its cities will be deleted.");
        assert_eq!(labels(&q), [("Accept", 3), ("Cancel", 4)]);
        assert_eq!(q.escape, None);
        layout.items.remove(3);
        assert_eq!(Question::from_layout(&layout).escape, Some(3));
    }

    /// Stacked buttons answer top to bottom, and a dialog with no text has an empty title and message.
    #[test]
    fn stacked_buttons_keep_their_order() {
        let layout = Layout {
            caption: String::new(),
            default_keys: true,
            items: vec![
                item(ItemKind::Button, 3, "Cancel", [25, 107, 245, 137]),
                item(ItemKind::Button, 1, "Save and Exit to Region", [25, 17, 245, 47]),
                item(ItemKind::Button, 2, "Exit Without Saving", [25, 62, 245, 92]),
                item(ItemKind::Button, 9, "  ", [0, 0, 10, 10]),
            ],
        };
        let q = Question::from_layout(&layout);
        assert_eq!((q.title.as_str(), q.text.as_str()), ("", ""));
        assert_eq!(labels(&q), [("Save and Exit to Region", 1), ("Exit Without Saving", 2), ("Cancel", 3)]);
        assert_eq!(q.answer_with(2).map(|a| a.label.as_str()), Some("Exit Without Saving"));
    }

    /// The front end sees the innermost question still waiting; an answer closes it for the front end at once and
    /// reaches the asker with the check box's state. Escape answers with the escape code, and only once.
    #[test]
    fn questions_are_answered_innermost_first() {
        let mut outer = Question::message_box("Outer", "", msg_box::style::OK_CANCEL).unwrap();
        outer.check = Some(Check { id: 5, label: "Again".into(), checked: true });
        let a = push(outer);
        let b = push(Question::message_box("Inner", "", msg_box::style::YES_NO).unwrap());
        assert!(is_open());
        assert_eq!(open().map(|o| o.serial), Some(b));
        assert!(!set_checked(b, true), "the inner question has no check box");
        assert!(escape(b));
        assert!(!answer(b, button::YES), "already answered");
        assert_eq!(open().map(|o| (o.serial, o.checked)), Some((a, true)));
        assert_eq!(take_reply(b), Some(Reply { code: button::CANCEL, checked: false }));
        assert!(set_checked(a, false));
        assert_eq!(take_reply(a), None, "not answered yet");
        assert!(answer(a, button::OK));
        assert_eq!(open(), None);
        assert_eq!(take_reply(a), Some(Reply { code: button::OK, checked: false }));
        assert!(!is_open());
        let c = push(Question { answers: vec![Answer { label: "Go".into(), code: 4 }], ..Question::default() });
        assert_eq!(end_all(0), 1);
        assert_eq!(take_reply(c).map(|r| r.code), Some(0), "no escape code: the quit's own code");
    }
}
