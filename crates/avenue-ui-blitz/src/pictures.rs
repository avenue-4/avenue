//! The pictures a page names with `url(...)`: the theme's own files (its `tex/` folder, by path) and pictures the
//! game serves at run time (`game://...`, item art drawn from the player's install). Nothing is ever fetched from a
//! disk path or the network.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

use avenue_ui::theme::ThemeAsset;
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};

/// Where relative picture paths of a stylesheet are resolved against.
pub const THEME_BASE: &str = "avenue://theme/";

/// Gives the bytes of a `game://` picture, or nothing when the game has no such picture.
pub type PictureSource = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// The pictures one document may load.
#[derive(Default)]
pub struct Pictures {
    theme: RwLock<HashMap<String, Bytes>>,
    game: RwLock<Option<PictureSource>>,
    /// How many pictures were handed to a document: a change means the document has new pictures to take in.
    delivered: AtomicUsize,
}

impl Pictures {
    /// Replaces the theme's pictures.
    pub fn set_theme(&self, assets: &[ThemeAsset]) {
        let map = assets.iter().map(|asset| (asset.path.clone(), Bytes::from(asset.bytes.as_ref().clone()))).collect();
        *self.theme.write().unwrap_or_else(std::sync::PoisonError::into_inner) = map;
    }

    /// Sets where `game://` pictures come from.
    pub fn set_game(&self, source: Option<PictureSource>) {
        *self.game.write().unwrap_or_else(std::sync::PoisonError::into_inner) = source;
    }

    /// How many pictures were delivered so far.
    pub fn delivered(&self) -> usize {
        self.delivered.load(Ordering::Acquire)
    }

    fn lookup(&self, url: &str, scheme: &str, path: &str) -> Option<Bytes> {
        match scheme {
            "avenue" => self.theme.read().unwrap_or_else(std::sync::PoisonError::into_inner).get(path).cloned(),
            "game" => {
                let source = self.game.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                source.and_then(|source| source(url)).map(Bytes::from)
            }
            _ => None,
        }
    }
}

impl NetProvider for Pictures {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url.to_string();
        let path = request.url.path().trim_start_matches('/');
        match self.lookup(&url, request.url.scheme(), path) {
            Some(bytes) => {
                handler.bytes(url, bytes);
                self.delivered.fetch_add(1, Ordering::AcqRel);
            }
            None => handler.error(url, "no such picture".to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_pictures_are_found_by_path_and_game_pictures_by_url() {
        let pictures = Pictures::default();
        pictures.set_theme(&[ThemeAsset { path: "tex/grain.png".into(), bytes: Arc::new(vec![1, 2, 3]) }]);
        assert_eq!(
            pictures.lookup("avenue://theme/tex/grain.png", "avenue", "tex/grain.png").as_deref(),
            Some(&[1, 2, 3][..])
        );
        assert!(pictures.lookup("avenue://theme/tex/none.png", "avenue", "tex/none.png").is_none());
        assert!(pictures.lookup("file:///etc/passwd", "file", "etc/passwd").is_none());
        assert!(pictures.lookup("game://art/1", "game", "1").is_none());
        pictures.set_game(Some(Arc::new(|url: &str| (url == "game://art/1").then(|| vec![9]))));
        assert_eq!(pictures.lookup("game://art/1", "game", "1").as_deref(), Some(&[9][..]));
    }
}
