//! WWW: the document loader WinHTML uses. [`system`] is WWWSystem,
//! [`url`] the URL it parses, [`cache`] its `NetworkFileCache` and [`cookie`] its
//! CookieManager; [`http`] holds the `HTTPClient` helpers the cookie
//! parser uses.

pub mod cache;
pub mod cookie;
pub mod http;
pub mod system;
pub mod url;

pub use system::{Job, JobUpdate, URLHandler, WWWSystem, WWWSystemInterface};
pub use url::URL;
