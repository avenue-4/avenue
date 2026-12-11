//! av_qa: tooling for the agents that fix the game, not part of the game. A Code Mode MCP server and CLI: one
//! tool, `execute`, runs a short TypeScript script (types stripped by oxc, run by `QuickJS` in a sandbox) against a
//! typed API (`api.d.ts`) over:
//!
//! - sessions: named headless games (`av_e2e::Game`) that live in a child process (`av_qa-host`, built from the
//!   caller's checkout into the caller's target dir) and persist across calls until idle or closed;
//! - live games: a hidden, muted avenue driven through its QA socket (`AVENUE_QA_SOCKET`), for the drawn frame;
//! - `qa.record`: a session's journal written out as an e2e test (crates/av-e2e/tests/qa_<name>.rs).
//!
//! docs/QA.md is the guide.

pub mod api;
pub mod engine;
pub mod host;
pub mod live;
pub mod mcp;
pub mod proto;
pub mod record;
pub mod script;
pub mod session;
