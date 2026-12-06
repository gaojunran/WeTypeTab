use tokio::sync::watch;
use wetype_core::{Engine, Scheme};

use super::Overlay;

pub fn scheme() -> Scheme {
    Scheme::Pinyin
}

pub fn start(_engine: Engine, _overlay: watch::Sender<Option<Overlay>>) -> Result<(), String> {
    Ok(())
}
