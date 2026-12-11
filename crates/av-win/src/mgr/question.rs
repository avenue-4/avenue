//! The modal loop of a question a front end hosts ([`crate::question`]).

use super::{ModalFrame, WindowManager};
use crate::ids;
use crate::question::{self, Question, Reply};

/// The handle a question's modal frame stands under: never a window's, so an end of modal posted for a window while
/// the question is open waits for it, as it waits for an inner modal dialog.
fn frame_handle(serial: u64) -> u64 {
    u64::MAX - serial
}

impl WindowManager {
    /// Asks the player a question a front end hosts, instead of running a dialog window modally, and returns the
    /// answer. No window is created. Until the front end answers, the window manager runs its modal loop as for a
    /// modal dialog: the frames go on, the game counts as modal, the gated windows get no input, and an end of modal
    /// for an outer modal window waits until the question is answered. Without an event queue to run, the question
    /// gets its escape answer at once, or the code of a dialog that could not run.
    pub fn ask(&self, question: Question) -> Reply {
        let checked = question.check.as_ref().is_some_and(|c| c.checked);
        let fallback = Reply { code: question.escape.unwrap_or(ids::MODAL_FAILED), checked };
        let Some(canvas) = self.canvas.borrow().clone() else { return fallback };
        let fw = self.framework();
        let serial = question::push(question);
        let handle = frame_handle(serial);
        self.modal_loops.borrow_mut().push(ModalFrame { win: handle, pump_depth: 0, result: None });
        {
            let v = self.rd(|s| s.modal_nest_count) + 1;
            self.upd(|s| s.modal_nest_count = v);
        };
        let reply = loop {
            if let Some(f) = self.modal_loops.borrow_mut().last_mut() {
                f.pump_depth = canvas.pump_depth() + 1;
            }
            match fw.as_ref() {
                Some(fw) => {
                    fw.pump_events();
                }
                None => canvas.pump_turn(),
            }
            if let Some(f) = self.modal_loops.borrow_mut().last_mut() {
                f.pump_depth = 0;
            }
            if let Some(fw) = fw.as_ref() {
                fw.on_idle();
            }
            if let Some(reply) = question::take_reply(serial) {
                break reply;
            }
        };
        self.modal_loops.borrow_mut().pop();
        {
            let v = self.rd(|s| s.modal_nest_count) - 1;
            self.upd(|s| s.modal_nest_count = v);
        };
        // An end of modal for the modal window under the question, posted while the question was open, ends it now.
        if let Some(modal) = self.get_modal_win() {
            let code = self.deferred_end_modal.borrow_mut().remove(&modal.win().handle());
            if let Some(code) = code {
                self.end_modal(&modal, code);
            }
        }
        reply
    }
}

#[cfg(test)]
mod tests {
    use crate::controls::msg_box::{button, style};
    use crate::question::{self, Question};

    /// Without an event queue the question cannot wait for its answer: it ends at once with its escape code.
    #[test]
    fn a_question_without_an_event_queue_takes_its_escape_answer() {
        let (wm, _gs) = crate::testing::setup(800, 600);
        let reply = wm.ask(Question::message_box("Quit?", "", style::YES_NO).unwrap());
        assert_eq!(reply.code, button::CANCEL);
        assert!(!question::is_open());
        assert!(!wm.is_modal());
    }
}
