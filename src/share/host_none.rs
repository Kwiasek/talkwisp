//! Stands in for the sharing side where it does not exist yet. Nothing can start it.

use std::sync::{Arc, Mutex};

use anyhow::{bail, Result};
use tokio::sync::oneshot;

use super::signal::Nat;
use super::{Item, Quality};

pub struct Viewer {
    pub client: u16,
    pub call: u32,
    pub answer: Option<oneshot::Sender<(String, Nat)>>,
}

impl Viewer {
    pub fn connected(&self) -> bool {
        false
    }
}

pub struct Host {
    pub share: u32,
    pub viewers: Arc<Mutex<Vec<Viewer>>>,
}

impl Host {
    pub fn start(_: u32, _: Item, _: Quality, _: bool, _: impl Fn(Option<String>) + Send + Clone + 'static) -> Result<Self> {
        bail!("not available on this system")
    }

    pub fn add(&self, _: u16, _: u32, _: impl FnOnce(String, Nat) + Send + 'static, _: impl FnOnce() + Send + 'static) -> bool {
        false
    }
}
