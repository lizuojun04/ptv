use crate::doc::Stamp;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    path::PathBuf,
};

#[derive(Serialize, Deserialize, Debug)]
pub enum Request {
    Start(Vec<String>),
    Get(PathBuf, Option<Stamp>),
    Save(PathBuf, Option<Stamp>, Patch),
    Listen(Vec<(PathBuf, Option<Stamp>)>, Vec<PathBuf>),
    List(PathBuf),
    Git(PathBuf),
    Change(Operation, Vec<(PathBuf, Stamp)>),
    Media(PathBuf, Option<Stamp>),
    Range(PathBuf, Stamp, u64),
    Search(PathBuf, Option<String>),
    Preview(PathBuf, usize),
}
#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum Operation {
    Create(PathBuf, bool),
    Delete(PathBuf),
    Move(PathBuf, PathBuf, bool),
}
impl Operation {
    pub fn affects(&self, path: &std::path::Path) -> bool {
        match self {
            Self::Move(from, _, true) | Self::Delete(from) => path.starts_with(from),
            _ => false,
        }
    }
}
#[derive(Serialize, Deserialize, Debug)]
pub enum Reply {
    Started(PathBuf, Vec<(PathBuf, bool)>),
    File(Option<Stamp>, Patch),
    Same,
    Saved(Stamp),
    List(Vec<(PathBuf, bool)>),
    Git(HashMap<PathBuf, u8>, Option<PathBuf>),
    Media(Stamp, u64, Vec<u8>),
    Bytes(Vec<u8>),
    Search(Vec<u8>),
    Preview(usize, Vec<Vec<u8>>),
    Changed(Vec<PathBuf>),
    Revision(Box<Revision>),
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Revision {
    pub path: PathBuf,
    pub previous: Stamp,
    pub version: Option<Stamp>,
    pub patch: Patch,
}

#[derive(Serialize, Deserialize)]
pub struct Failure {
    os: Option<i32>,
    message: String,
}
impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        Self {
            os: e.raw_os_error(),
            message: e.to_string(),
        }
    }
}
impl From<Failure> for io::Error {
    fn from(e: Failure) -> Self {
        match e.os {
            Some(n) => Self::from_raw_os_error(n),
            None => Self::other(e.message),
        }
    }
}
pub type Answer = (u64, Result<Reply, Failure>);

// Offsets count bytes. Common prefixes can end inside a UTF-8 code point.
#[derive(Serialize, Deserialize, Debug)]
pub struct Patch {
    head: usize,
    tail: usize,
    data: Vec<u8>,
}
impl Patch {
    pub fn between(old: &[u8], next: &[u8]) -> Self {
        let head = old.iter().zip(next).take_while(|(a, b)| a == b).count();
        let tail = old[head..]
            .iter()
            .rev()
            .zip(next[head..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        Self {
            head,
            tail,
            data: next[head..next.len() - tail].into(),
        }
    }
    pub fn apply(self, old: &[u8]) -> io::Result<Vec<u8>> {
        if self.head > old.len() || self.tail > old.len() - self.head {
            return Err(io::Error::other("Invalid revision"));
        }
        if self.head + self.tail == 0 {
            return Ok(self.data);
        }
        Ok([&old[..self.head], &self.data, &old[old.len() - self.tail..]].concat())
    }
}
pub fn send(w: &mut impl Write, msg: &impl Serialize) -> io::Result<()> {
    let payload = bincode::serialize(msg).map_err(io::Error::other)?;
    let len = u32::try_from(payload.len()).map_err(io::Error::other)?;
    w.write_all(&len.to_be_bytes())?;
    w.write_all(&payload)?;
    w.flush()
}
pub fn recv<T: DeserializeOwned>(r: &mut impl Read) -> io::Result<T> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let mut buf = Vec::new();
    let n = u32::from_be_bytes(len) as u64;
    r.take(n).read_to_end(&mut buf)?;
    if buf.len() as u64 != n {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    bincode::deserialize(&buf).map_err(io::Error::other)
}
