//! The routes: the inspector page, `/events`, and the `/api/*` endpoints.
//!
//! | Method | Path | Body | Answer |
//! |---|---|---|---|
//! | GET | `/` | | the inspector page |
//! | GET | `/events` | | server-sent events ([`super::sse`]) |
//! | GET | `/api/state` | | [`StateView`](crate::api::StateView) |
//! | GET | `/api/frame.png` | | the current frame; `ETag: "v<N>"`, `If-None-Match` gives 304 |
//! | GET | `/api/hitboxes` | | [`Hitbox`](crate::api::Hitbox) list |
//! | GET | `/api/scenes` | | [`SceneInfo`](crate::api::SceneInfo) list |
//! | POST | `/api/action` | [`ApiAction`] | [`Outcome`](crate::api::Outcome) |
//! | POST | `/api/click` | [`ClickTarget`] | `Outcome` |
//! | POST | `/api/key` | [`KeyPress`] | `Outcome` |
//! | POST | `/api/type` | `{"text"}` | `Outcome` |
//! | POST | `/api/input` | [`InputEvent`] or a list of them | `Outcome` |
//!
//! Errors are `{"error": "..."}`. No endpoint takes a filesystem path.

use std::sync::Arc;

use serde::Deserialize;

use super::http::{Method, PAGE_CSP, Response};
use super::sse::Hub;
use crate::api::{
    ApiAction, ClickTarget, Command, FrameRef, InputEvent, KeyPress, MAX_INPUT_EVENTS, MAX_TYPED_CHARS, Reply,
};

/// The inspector: one self-contained page.
pub const INSPECTOR: &str = include_str!("../inspector.html");

/// Every route the server answers.
pub const ROUTES: &[(Method, &str)] = &[
    (Method::Get, "/"),
    (Method::Get, "/events"),
    (Method::Get, "/api/state"),
    (Method::Get, "/api/frame.png"),
    (Method::Get, "/api/hitboxes"),
    (Method::Get, "/api/scenes"),
    (Method::Post, "/api/action"),
    (Method::Post, "/api/click"),
    (Method::Post, "/api/key"),
    (Method::Post, "/api/type"),
    (Method::Post, "/api/input"),
];

/// One route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Page,
    Events,
    State,
    Frame,
    Hitboxes,
    Scenes,
    Action,
    Click,
    Key,
    Type,
    Input,
}

impl Route {
    fn of(path: &str) -> Option<Route> {
        Some(match path {
            "/" => Route::Page,
            "/events" => Route::Events,
            "/api/state" => Route::State,
            "/api/frame.png" => Route::Frame,
            "/api/hitboxes" => Route::Hitboxes,
            "/api/scenes" => Route::Scenes,
            "/api/action" => Route::Action,
            "/api/click" => Route::Click,
            "/api/key" => Route::Key,
            "/api/type" => Route::Type,
            "/api/input" => Route::Input,
            _ => return None,
        })
    }
}

/// The route of a request: 404 for an unknown path, 405 (with `Allow`) for the wrong method.
pub fn find(method: Method, path: &str) -> Result<Route, Response> {
    let Some(&(allowed, _)) = ROUTES.iter().find(|(_, known)| *known == path) else {
        return Err(Response::error(404, &format!("nothing at {path}")));
    };
    if allowed != method {
        let message = format!("{path} takes {}", allowed.as_str());
        return Err(Response::error(405, &message).with_header("Allow", allowed.as_str()));
    }
    Route::of(path).ok_or_else(|| Response::error(404, &format!("nothing at {path}")))
}

/// The command a GET route asks the engine for; `None` for the routes the server answers itself.
#[must_use]
pub fn get_command(route: Route) -> Option<Command> {
    match route {
        Route::State => Some(Command::State),
        Route::Frame => Some(Command::Frame),
        Route::Hitboxes => Some(Command::Hitboxes),
        Route::Scenes => Some(Command::Scenes),
        _ => None,
    }
}

/// `POST /api/type`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Typed {
    text: String,
}

/// `POST /api/input`: one event, or a few in order.
#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    Many(Vec<InputEvent>),
    One(InputEvent),
}

fn parse<'a, T: Deserialize<'a>>(body: &'a [u8]) -> Result<T, Response> {
    serde_json::from_slice(body).map_err(|e| Response::error(400, &format!("bad JSON: {e}")))
}

/// The command a POST route sends to the engine, read from its JSON body.
pub fn post_command(route: Route, body: &[u8]) -> Result<Command, Response> {
    Ok(match route {
        Route::Action => Command::Action(parse::<ApiAction>(body)?),
        Route::Click => {
            let target = parse::<ClickTarget>(body)?;
            if matches!(&target, ClickTarget::Selector { selector } if selector.trim().is_empty()) {
                return Err(Response::error(400, "the selector is empty"));
            }
            Command::Click(target)
        }
        Route::Key => {
            let key = parse::<KeyPress>(body)?;
            if key.key.is_empty() || key.key.chars().count() > 32 {
                return Err(Response::error(400, "the key must be a KeyboardEvent.key name of 1 to 32 characters"));
            }
            Command::Key(key)
        }
        Route::Type => {
            let typed = parse::<Typed>(body)?;
            if typed.text.chars().count() > MAX_TYPED_CHARS {
                return Err(Response::error(
                    400,
                    &format!("at most {MAX_TYPED_CHARS} characters can be typed at once"),
                ));
            }
            Command::Type(typed.text)
        }
        Route::Input => {
            let events = match parse::<OneOrMany>(body)
                .map_err(|_| Response::error(400, "bad JSON: expected an input event or a list of them"))?
            {
                OneOrMany::One(event) => vec![event],
                OneOrMany::Many(events) => events,
            };
            if events.is_empty() || events.len() > MAX_INPUT_EVENTS {
                return Err(Response::error(400, &format!("send 1 to {MAX_INPUT_EVENTS} input events at once")));
            }
            Command::Input(events)
        }
        _ => return Err(Response::error(405, "this route takes no body")),
    })
}

/// The inspector page, with its Content Security Policy.
#[must_use]
pub fn page() -> Response {
    Response::new(200, "text/html; charset=utf-8", INSPECTOR.as_bytes().to_vec())
        .with_header("Content-Security-Policy", PAGE_CSP)
        .with_header("X-Frame-Options", "DENY")
        .with_header("Referrer-Policy", "no-referrer")
}

/// The ETag of a frame version.
#[must_use]
pub fn etag(version: u64) -> String {
    format!("\"v{version}\"")
}

/// The answer to an engine's reply. `if_none_match` is the request's header, for the frame.
#[must_use]
pub fn answer(route: Route, reply: Reply, if_none_match: Option<&str>, hub: &Hub) -> Response {
    match (route, reply) {
        (_, Reply::Error(error)) => Response::error(error.status, &error.error),
        (Route::State, Reply::State(view)) => Response::json(200, &view),
        (Route::Hitboxes, Reply::Hitboxes(list)) => Response::json(200, &list),
        (Route::Scenes, Reply::Scenes(list)) => Response::json(200, &list),
        (Route::Frame, Reply::Frame(frame)) => frame_answer(&frame, if_none_match, hub),
        (Route::Action | Route::Click | Route::Key | Route::Type | Route::Input, Reply::Outcome(outcome)) => {
            Response::json(200, &outcome)
        }
        (route, reply) => Response::error(500, &format!("the engine answered {route:?} with {}", reply_name(&reply))),
    }
}

fn reply_name(reply: &Reply) -> &'static str {
    match reply {
        Reply::State(_) => "a state",
        Reply::Outcome(_) => "an outcome",
        Reply::Hitboxes(_) => "hitboxes",
        Reply::Scenes(_) => "scenes",
        Reply::Frame(_) => "a frame",
        Reply::Error(_) => "an error",
    }
}

/// The frame as PNG, encoded once per version (fast compression: the inspector asks for every new frame).
fn frame_answer(frame: &FrameRef, if_none_match: Option<&str>, hub: &Hub) -> Response {
    let tag = etag(frame.version);
    if if_none_match.is_some_and(|sent| sent.split(',').any(|one| one.trim() == tag)) {
        return Response::new(304, "image/png", Vec::new()).with_header("ETag", tag);
    }
    let png = match hub.png(frame.version) {
        Some(png) => png,
        None => match crate::frame::encode_png(frame.width, frame.height, &frame.rgba, true) {
            Ok(png) => {
                let png = Arc::new(png);
                hub.keep_png(frame.version, Arc::clone(&png));
                png
            }
            Err(e) => return Response::error(500, &e),
        },
    };
    Response::new(200, "image/png", png.as_ref().clone()).with_header("ETag", tag)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{ApiError, Button};

    #[test]
    fn routes_are_found_by_method_and_path() {
        assert_eq!(find(Method::Get, "/api/state"), Ok(Route::State));
        assert_eq!(find(Method::Post, "/api/input"), Ok(Route::Input));
        assert_eq!(find(Method::Get, "/nope").map_err(|r| r.status), Err(404));
        let wrong = find(Method::Post, "/api/state").expect_err("GET only");
        assert_eq!(wrong.status, 405);
        assert!(wrong.headers.contains(&("Allow", "GET".to_owned())));
        for (method, path) in ROUTES {
            assert!(find(*method, path).is_ok(), "{path}");
        }
    }

    #[test]
    fn post_bodies_become_commands() {
        let input = post_command(Route::Input, br#"{"type":"down","x":10,"y":20}"#).expect("one event");
        assert_eq!(input, Command::Input(vec![InputEvent::Down { x: 10.0, y: 20.0, button: Button::Primary }]));
        let many = post_command(Route::Input, br#"[{"type":"move","x":1,"y":2},{"type":"leave"}]"#).expect("a list");
        assert_eq!(many, Command::Input(vec![InputEvent::Move { x: 1.0, y: 2.0 }, InputEvent::Leave]));
        let click = post_command(Route::Click, br#"{"selector":"[data-speed=\"3\"]"}"#).expect("a selector");
        assert_eq!(click, Command::Click(ClickTarget::Selector { selector: "[data-speed=\"3\"]".into() }));
        let point = post_command(Route::Click, br#"{"x":5,"y":6,"button":"secondary"}"#).expect("a point");
        assert_eq!(point, Command::Click(ClickTarget::Point { x: 5.0, y: 6.0, button: Button::Secondary }));
        let key = post_command(Route::Key, br#"{"key":"Enter","shift":true}"#).expect("a key");
        assert_eq!(key, Command::Key(KeyPress { key: "Enter".into(), shift: true, ..KeyPress::default() }));
        assert_eq!(post_command(Route::Type, br#"{"text":"45"}"#), Ok(Command::Type("45".into())));
        let action = post_command(Route::Action, br#"{"action":"speed","value":2}"#).expect("an action");
        assert_eq!(action, Command::Action(ApiAction::Speed { value: 2 }));
    }

    #[test]
    fn bad_bodies_are_400() {
        let status = |route, body: &[u8]| post_command(route, body).map_err(|r| r.status);
        assert_eq!(status(Route::Action, br#"{"action":"speed","value":2,"extra":1}"#), Err(400), "unknown field");
        assert_eq!(status(Route::Action, br#"{"action":"format-disk"}"#), Err(400), "unknown action");
        assert_eq!(status(Route::Action, b"not json"), Err(400));
        assert_eq!(status(Route::Input, br#"{"type":"down","x":1,"y":1,"z":1}"#), Err(400), "unknown field");
        assert_eq!(status(Route::Input, b"[]"), Err(400), "nothing to do");
        let too_many = format!("[{}]", vec![r#"{"type":"leave"}"#; MAX_INPUT_EVENTS + 1].join(","));
        assert_eq!(status(Route::Input, too_many.as_bytes()), Err(400));
        let at_cap = format!("[{}]", vec![r#"{"type":"leave"}"#; MAX_INPUT_EVENTS].join(","));
        assert!(status(Route::Input, at_cap.as_bytes()).is_ok());
        let long = format!(r#"{{"text":"{}"}}"#, "a".repeat(MAX_TYPED_CHARS + 1));
        assert_eq!(status(Route::Type, long.as_bytes()), Err(400));
        let at_limit = format!(r#"{{"text":"{}"}}"#, "é".repeat(MAX_TYPED_CHARS));
        assert!(status(Route::Type, at_limit.as_bytes()).is_ok(), "characters are counted, not bytes");
        assert_eq!(status(Route::Type, br#"{"text":"a","path":"/etc"}"#), Err(400));
        assert_eq!(status(Route::Key, br#"{"key":""}"#), Err(400));
        assert_eq!(status(Route::Click, br#"{"selector":"  "}"#), Err(400));
        assert_eq!(status(Route::State, b"{}"), Err(405));
    }

    #[test]
    fn replies_become_answers() {
        let hub = Hub::default();
        let error = answer(Route::Click, Reply::Error(ApiError::not_found("nothing matches .x")), None, &hub);
        assert_eq!((error.status, error.body), (404, br#"{"error":"nothing matches .x"}"#.to_vec()));
        let scenes = answer(Route::Scenes, Reply::Scenes(Vec::new()), None, &hub);
        assert_eq!((scenes.status, scenes.content_type, scenes.body), (200, "application/json", b"[]".to_vec()));
        let mismatch = answer(Route::State, Reply::Scenes(Vec::new()), None, &hub);
        assert_eq!(mismatch.status, 500);
    }

    #[test]
    fn frames_are_png_with_an_etag() {
        let hub = Hub::default();
        let frame = FrameRef { version: 9, width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 255].into() };
        let png = answer(Route::Frame, Reply::Frame(frame.clone()), None, &hub);
        assert_eq!((png.status, png.content_type), (200, "image/png"));
        assert!(png.body.starts_with(b"\x89PNG"));
        assert!(png.headers.contains(&("ETag", "\"v9\"".to_owned())));
        assert_eq!(hub.png(9).as_deref(), Some(&png.body), "encoded once, kept for the next reader");
        let same = answer(Route::Frame, Reply::Frame(frame.clone()), Some("\"v9\""), &hub);
        assert_eq!((same.status, same.body.len()), (304, 0));
        let older = answer(Route::Frame, Reply::Frame(frame), Some("\"v8\""), &hub);
        assert_eq!(older.status, 200);
    }

    #[test]
    fn the_page_is_served_with_its_policy() {
        let page = page();
        assert_eq!((page.status, page.content_type), (200, "text/html; charset=utf-8"));
        assert!(page.headers.contains(&("Content-Security-Policy", PAGE_CSP.to_owned())));
        assert!(page.headers.contains(&("X-Frame-Options", "DENY".to_owned())));
    }

    /// The page loads nothing from elsewhere: no URL with a scheme, no CDN font, and live updates come from this
    /// server's own `/events`.
    #[test]
    fn inspector_is_self_contained() {
        for scheme in ["http://", "https://", "//cdn", "@import", "url(http"] {
            assert!(!INSPECTOR.contains(scheme), "the page names {scheme}");
        }
        assert!(INSPECTOR.contains("new EventSource(\"/events\")"));
        assert!(INSPECTOR.trim_start().starts_with("<!doctype html>"));
    }

    /// Every `/api/...` path the page uses is a route the server answers.
    #[test]
    fn inspector_routes_exist() {
        let mut used = Vec::new();
        for (at, _) in INSPECTOR.match_indices("\"/api/") {
            let rest = &INSPECTOR[at + 1..];
            let end = rest.find(['"', '?']).unwrap_or(rest.len());
            used.push(&rest[..end]);
        }
        assert!(used.len() >= 8, "{used:?}");
        for path in used {
            assert!(ROUTES.iter().any(|(_, known)| *known == path), "the page uses {path}, which is not a route");
        }
    }
}
