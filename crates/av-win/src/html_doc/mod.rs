//! WWW document model: the HTML document, its static tables and shared helpers. The window side is [`crate::html`].
//! The tokenizer routines (`GetToken`, `ParseCDATA`, `SplitTag`, `StripWhiteSpace`, `ParseAttributeList`, `FindAttribute`, `SkipUntilToken`, `SkipDocumentWhitespace`), `GetStringForEscape`, the static tables (the tag list, the `sFirst*` sets, the entity map) and the shared helpers (`IsSpace`, `Advance`, `Backspace`, `SetColor`, `SetLength`, `SetPixels`, `StringLeftEquals`) have been verified for behaviour.
//! The element tree (`elements`: element types and their subclasses, text segments with entity decoding, `FixTextSegmentWhitespace` and `GetFont`) and the recursive-descent parser (`parser`: `ParseSGMLElements` down through every `Parse*` routine, `Init`, `SetBaseURL`, `FindAnchor`, `Push`/`PopFont`) have been verified to build the same trees for the game's documents. The framework services the parser uses (colours, fonts, URLs, the WWW system, the window) are reached through `elements::HtmlEnv`.
//! Layout and drawing (`display`: the draw context and the layout, `PostLayout`, draw and inline methods) have been verified to lay out and draw the same documents identically.
//! The window side (`InternalSetDocument`, `Paint`, scrolling, links) is [`crate::html`]; the `HtmlEnv` over the game's services is `env`.

pub mod display;
pub mod document;
pub mod elements;
pub mod env;
pub mod parser;
pub mod shared;
pub mod tables;

pub use document::HTMLDocument;
