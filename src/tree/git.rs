use super::{HashMap, Icon, Path, PathBuf};
use ratatui::style::Color;
use std::{ffi::OsStr, os::unix::ffi::OsStrExt, process::Command, sync::mpsc};

const STAGED: u8 = 1;
const DIRTY: u8 = 2;
const RENAMED: u8 = 4;
const DELETED: u8 = 8;
const MERGE: u8 = 16;
const NEW: u8 = 32;
const IGNORED: u8 = 64;
const NEW_DIR: u8 = 128;

const SIGNS: [(u8, &str, u32); 7] = [
    (STAGED, "", 0x00ffff),
    (DIRTY, "󰺕", 0xffd700),
    (RENAMED, "➜", 0x7dcfff),
    (DELETED, "", 0xdb4b4b),
    (MERGE, "", 0xff9e64),
    (NEW, "󰸳", 0x8aff8a),
    (IGNORED, "󱥸", 0x565f89),
];

type Marks = HashMap<PathBuf, u8>;

#[derive(Default)]
pub(super) struct Git {
    marks: Marks,
    pub metadata: Option<PathBuf>,
    pending: Option<mpsc::Receiver<Marks>>,
    queued: Option<PathBuf>,
}
pub(crate) fn inspect(root: &Path) -> (Marks, Option<PathBuf>) {
    if let Some(repo) = root.ancestors().find(|p| p.join(".git").exists()) {
        (status_in(root, repo), Some(repo.join(".git")))
    } else {
        (Marks::new(), None)
    }
}
fn status_in(root: &Path, repo: &Path) -> Marks {
    let out = Command::new("git")
        .current_dir(root)
        .args([
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain=v1",
            "--untracked-files=normal",
            "-z",
            "--ignored=matching",
            "--",
            ".",
        ])
        .output();
    match out {
        Ok(out) if out.status.success() => parse(repo, &out.stdout),
        _ => Marks::new(),
    }
}
impl Git {
    pub(super) fn set(&mut self, marks: Marks, meta: Option<PathBuf>) {
        self.marks = marks;
        self.metadata = meta
    }

    pub fn refresh(&mut self, root: &Path) {
        if self.pending.is_some() {
            self.queued = Some(root.into());
            return;
        }
        let repo = root.ancestors().find(|p| p.join(".git").exists());
        self.metadata = repo.map(|p| p.join(".git"));
        let Some(repo) = repo else {
            self.marks.clear();
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let repo = repo.to_owned();
        let root = root.to_owned();
        std::thread::spawn(move || {
            let marks = status_in(&root, &repo);
            let _ = tx.send(marks);
        });
    }
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        let marks = match rx.try_recv() {
            Ok(marks) => marks,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => Marks::new(),
        };
        self.pending = None;
        if let Some(root) = self.queued.take() {
            self.refresh(&root)
        }
        if self.marks == marks {
            return false;
        }
        self.marks = marks;
        true
    }
    pub fn ignored(&self, path: &Path) -> bool {
        self.marks.get(path) == Some(&IGNORED)
    }
    pub fn icons(&self, path: &Path) -> impl Iterator<Item = Icon> {
        let flags = self.flags(path);
        SIGNS.into_iter().filter_map(move |(flag, symbol, color)| {
            (flags & flag != 0).then_some((symbol, Color::from_u32(color)))
        })
    }
    fn flags(&self, path: &Path) -> u8 {
        if self.marks.is_empty() {
            return 0;
        }
        if let Some(&flags) = self.marks.get(path) {
            return flags;
        }
        for parent in path.ancestors().skip(1) {
            if let Some(&flags) = self.marks.get(parent) {
                return if flags & (IGNORED | NEW_DIR) != 0 {
                    flags
                } else {
                    0
                };
            }
        }
        0
    }
}

fn status(xy: &[u8]) -> u8 {
    match xy {
        b"!!" => IGNORED,
        b"??" | b" A" => NEW,
        b"AA" | b"AU" => MERGE | NEW,
        b"DU" => DELETED | MERGE,
        b"UU" | b"UD" | b"UA" => MERGE,
        b"DD" | b" D" | b"D " | b"RD" => DELETED,
        b"R " | b" R" => RENAMED,
        b"RM" | b"RT" => RENAMED | DIRTY,
        b"MM" | b"AM" | b"TM" | b"MT" | b"AT" | b"TT" => STAGED | DIRTY,
        b"M " | b"T " | b"C " | b"A " | b"MD" | b"AD" => STAGED,
        _ => DIRTY,
    }
}

fn parse(repo: &Path, bytes: &[u8]) -> Marks {
    let mut marks = Marks::new();
    let mut fields = bytes.split(|&b| b == 0);
    while let Some(row) = fields.next() {
        if row.len() < 4 {
            continue;
        }
        let xy = &row[..2];
        if xy.iter().any(|c| matches!(c, b'R' | b'C')) {
            fields.next();
        }
        let flags = status(xy);
        let path = repo.join(OsStr::from_bytes(&row[3..]));
        for p in path.ancestors().take_while(|p| *p != repo) {
            let state = marks.entry(p.to_owned()).or_default();
            if *state & flags == flags {
                break;
            }
            *state |= flags;
            if flags == IGNORED {
                break;
            }
        }
        if flags == NEW && row.ends_with(b"/") {
            *marks.entry(path).or_default() |= NEW_DIR;
        }
    }
    marks
}

#[cfg(test)]
mod tests;
