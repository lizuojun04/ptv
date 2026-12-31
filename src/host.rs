mod client;
mod daemon;
mod mesh;
pub mod pending;
mod state;
pub use client::*;
pub use daemon::{bridge, serve};

use crate::{
    layout::Layout,
    workspace::{
        self,
        wire::{Failure, recv, send},
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs, io,
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

fn home() -> PathBuf {
    PathBuf::from(env::var_os("HOME").unwrap())
}
fn dir() -> PathBuf {
    env::var_os("PTV_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home().join(".local/state"))
                .join("ptv")
        })
}
fn socket() -> PathBuf {
    dir().join("host.sock")
}
pub fn short(p: &Path, base: &Path) -> String {
    p.strip_prefix(base).map_or_else(
        |_| p.display().to_string(),
        |x| {
            if x.as_os_str().is_empty() {
                "~".into()
            } else {
                format!("~/{}", x.display())
            }
        },
    )
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Pane {
    pub tab: usize,
    pub positions: BTreeMap<usize, (usize, usize)>,
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
pub struct Side {
    pub files: bool,
    pub expanded: BTreeSet<PathBuf>,
    pub selected: Option<PathBuf>,
    pub hidden: bool,
    pub ignored: bool,
    pub outline: bool,
    pub folded: BTreeSet<usize>,
    pub heading: usize,
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct View {
    pub root: PathBuf,
    pub tabs: Vec<PathBuf>,
    pub layout: Layout,
    pub panes: BTreeMap<usize, Pane>,
    pub active: usize,
    pub side: Side,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Window {
    pub number: u64,
    pub name: String,
    pub revision: u64,
    pub view: View,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub number: u64,
    pub name: String,
    pub folder: String,
    pub count: usize,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub name: String,
    pub online: bool,
    pub links: Vec<String>,
    pub aliases: Vec<String>,
    pub direct: Option<String>,
    pub windows: Option<Vec<Summary>>,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Catalog {
    pub local: String,
    pub nodes: Vec<Node>,
    pub last: Option<(String, u64)>,
}
impl Catalog {
    pub fn node(&self, id: &str) -> io::Result<&Node> {
        self.nodes
            .iter()
            .find(|n| n.id == id)
            .ok_or_else(|| io::Error::other("Host not found"))
    }
    pub fn find(&self, key: &str) -> io::Result<&Node> {
        if key.is_empty() {
            return self.node(&self.local);
        }
        if let Ok(n) = self.node(key) {
            return Ok(n);
        }
        let mut nodes = self
            .nodes
            .iter()
            .filter(|n| n.name == key || n.aliases.iter().any(|a| a == key));
        let n = nodes
            .next()
            .ok_or_else(|| io::Error::other("Unknown host · connect an SSH alias first"))?;
        if nodes.next().is_some() {
            return Err(io::Error::other("Ambiguous host · specify its ID"));
        }
        Ok(n)
    }
}
#[derive(Serialize, Deserialize)]
pub enum Op {
    Open(Vec<String>, bool),
    New(String),
    Read(u64),
    Save(u64, u64, Box<View>),
    Delete(u64),
    Rename(Option<u64>, String),
}
#[derive(Serialize, Deserialize)]
enum Admin {
    List,
    Connect(String, Option<String>),
    Disconnect(String),
    Last(String, u64),
    Stop,
}
#[derive(Serialize, Deserialize)]
enum Access {
    Admin(Admin),
    Peer,
    Route(String),
    Watch,
}
#[derive(Serialize, Deserialize)]
enum Service {
    Files,
    Manage(Op),
}
type Answer<T> = Result<T, Failure>;
fn answer<T: Serialize>(w: &mut impl io::Write, res: io::Result<T>) -> io::Result<()> {
    send(w, &res.map_err(Failure::from))
}
fn read<T: serde::de::DeserializeOwned>(r: &mut impl io::Read) -> io::Result<T> {
    recv::<Answer<T>>(r)?.map_err(io::Error::from)
}
