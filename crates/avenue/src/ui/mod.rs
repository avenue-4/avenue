//! UI screens and widgets the boot shows.
//! They live in this crate until UI gets its own (cWinApp creates the
//! screens directly and they call back into it through `SL::spWinApp`).

pub mod splash;
pub mod win_gen_transparent;
pub mod win_text;
