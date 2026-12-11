//! `Log` logging service.
//! The log service is created directly by the application's system-services setup rather than by a COM director, and is registered right after the message server.
//! The framework's debug streams default to a null stream, so by default nothing logged reaches any output.
//! Here the default back end turns messages into `tracing` events instead (see [`backend::TracingOutputBackEnd`]), which are equally invisible until a subscriber is installed.

pub mod backend;
pub mod levels;
pub mod service;

pub use backend::{DefaultOutputBackEnd, LogStream, OutputBackEnd, OutputBackEndBase, TracingOutputBackEnd};
pub use service::{DeferredOutputData, LogService};
