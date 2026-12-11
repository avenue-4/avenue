//! Script layer of `Frame`: the Lua 5.0 glue (`Lua5`), the `<TAG attr=value>`
//! interpreter (`Script`), the LEGACY UI scripts (`UIScript`) and the Lua
//! script server (`LuaScriptServer`). Reimplemented 1:1 from the `SimCity` 4
//! Mac original; see docs/reference/script.md.

pub mod ids;
pub mod lua;
pub mod terp;
mod thread_state;
pub mod ui;
