mod find;
pub(crate) mod git;
mod remote;
use crate::workspace;
use crate::{
    clip,
    doc::{Stamp, stamp},
    palette, rich,
};
use ratatui::prelude::*;
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    sync::LazyLock,
};

type Icon = (&'static str, Color);
static ICONS: LazyLock<HashMap<(&str, &str), Icon>> = LazyLock::new(|| {
    include_str!("../assets/icons.tsv")
        .lines()
        .map(|s| {
            let mut it = s.split('\t');
            let key = (it.next().unwrap(), it.next().unwrap());
            let glyph = it.next().unwrap();
            let color = u32::from_str_radix(&it.next().unwrap()[1..], 16).unwrap();
            (key, (glyph, Color::from_u32(color)))
        })
        .collect()
});
pub fn icon(name: &str) -> Icon {
    let lower = name.to_lowercase();
    for s in [name, &lower] {
        if let Some(v) = ICONS.get(&("file", s)) {
            return *v;
        }
        for (i, _) in s.match_indices('.') {
            if let Some(v) = ICONS.get(&("ext", &s[i + 1..])) {
                return *v;
            }
        }
    }
    ICONS[&("file", "")]
}

struct Node {
    path: PathBuf,
    dir: bool,
    depth: usize,
}
pub struct Tree {
    find: find::Find,
    remote: remote::Remote,
    pub error: Option<String>,
    git: git::Git,
    pub root: PathBuf,
    nodes: Vec<Node>,
    listed: Vec<(PathBuf, Option<Stamp>)>,
    rows: Vec<usize>,
    pub(crate) show_ignored: bool,
    pub(crate) show_hidden: bool,
    pub(crate) expanded: HashSet<PathBuf>,
    idx: usize,
    pub clipboard: Option<(PathBuf, bool)>,
    pub visible: bool,
}
pub fn name(p: &Path) -> String {
    label(p.file_name().unwrap_or_default()).into_owned()
}
fn label(file: &std::ffi::OsStr) -> std::borrow::Cow<'_, str> {
    let text = file.to_string_lossy();
    if text.chars().any(char::is_control) {
        rich::clean(&text).replace('\n', "⏎").into()
    } else {
        text
    }
}
pub fn entries(root: &Path) -> io::Result<Vec<(PathBuf, bool)>> {
    let mut entries = fs::read_dir(root)?
        .filter_map(Result::ok)
        .map(|e| {
            let d = e
                .file_type()
                .is_ok_and(|t| t.is_dir() || t.is_symlink() && e.path().is_dir());
            (!d, e.file_name())
        })
        .collect::<Vec<_>>();
    entries.sort_unstable();
    Ok(entries
        .into_iter()
        .map(|(file, name)| (root.join(name), !file))
        .collect())
}
fn list(
    root: &Path,
    depth: usize,
    expanded: &HashSet<PathBuf>,
    nodes: &mut Vec<Node>,
) -> io::Result<()> {
    for (path, dir) in entries(root)? {
        let child = (dir && expanded.contains(&path)).then(|| path.clone());
        nodes.push(Node { dir, depth, path });
        if let Some(child) = child {
            list(&child, depth + 1, expanded, nodes)?
        }
    }
    Ok(())
}
impl Tree {
    pub fn new(root: PathBuf, visible: bool) -> Self {
        Self {
            root,
            nodes: vec![],
            find: find::Find::default(),
            remote: remote::Remote::default(),
            error: None,
            listed: vec![],
            rows: vec![],
            show_ignored: false,
            show_hidden: true,
            git: git::Git::default(),
            expanded: HashSet::new(),
            idx: 0,
            clipboard: None,
            visible,
        }
    }
    pub fn poll(&mut self) -> bool {
        if let Some(m) = workspace::mount(&self.root) {
            return self.update_remote(m);
        }
        if !self.git.poll() {
            return false;
        }
        self.filter(self.selected().map(Path::to_owned));
        true
    }
    pub fn refresh_git(&mut self) {
        if let Some(m) = workspace::mount(&self.root) {
            self.remote.git(&m, &self.root);
            return;
        }
        self.git.refresh(&self.root);
    }
    pub fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        self.filter(self.selected().map(Path::to_owned));
    }
    pub fn toggle_ignored(&mut self) {
        self.show_ignored = !self.show_ignored;
        self.filter(self.selected().map(Path::to_owned));
    }
    fn filter(&mut self, focus: Option<PathBuf>) {
        self.rows.clear();
        let occurrence = self.find.reset_names(self.idx);
        let mut hidden = usize::MAX;
        for (i, node) in self.nodes.iter().enumerate() {
            if node.depth > hidden {
                continue;
            }
            let file = node.path.file_name().unwrap();
            if (!self.show_hidden && file.as_encoded_bytes().starts_with(b"."))
                || (!self.show_ignored && self.git.ignored(&node.path))
            {
                hidden = node.depth;
                continue;
            }
            hidden = usize::MAX;
            if focus.as_ref() == Some(&node.path) {
                self.idx = self.rows.len();
            }
            self.rows.push(i);
            self.find.names.push(&label(file));
        }
        self.idx = self.idx.min(self.rows.len().saturating_sub(1));
        self.reindex(occurrence);
    }
    pub fn dirs(&self) -> impl Iterator<Item = &PathBuf> {
        std::iter::once(&self.root)
            .chain(self.expanded.iter())
            .chain(&self.git.metadata)
    }
    fn node(&self, row: usize) -> Option<&Node> {
        self.rows.get(row).map(|&i| &self.nodes[i])
    }
    pub fn selected(&self) -> Option<&Path> {
        self.node(self.idx).map(|e| e.path.as_path())
    }
    pub fn selected_file(&self) -> Option<&Path> {
        self.node(self.idx)
            .filter(|n| !n.dir)
            .map(|n| n.path.as_path())
    }
    pub fn contains(&self, path: &Path) -> bool {
        self.nodes.iter().any(|n| n.path == path) || path.symlink_metadata().is_ok()
    }
    pub fn path_text(&self, key: char) -> Option<String> {
        let path = self.selected()?;
        let full = workspace::display(path);
        let value = match key {
            'c' => full.as_os_str(),
            'd' => full.parent()?.as_os_str(),
            'f' => path.file_name()?,
            'n' => path.file_stem()?,
            'r' => path.strip_prefix(&self.root).ok()?.as_os_str(),
            _ => return None,
        };
        Some(value.to_string_lossy().into_owned())
    }
    pub fn target(&self) -> &Path {
        let p = self.selected().unwrap_or(&self.root);
        if self.node(self.idx).is_none_or(|n| n.dir) {
            p
        } else {
            p.parent().unwrap()
        }
    }
    pub fn sync(&mut self) -> io::Result<()> {
        if self.listed.is_empty() || self.listed.iter().any(|(p, old)| stamp(p) != *old) {
            return self.refresh(None);
        }
        self.refresh_git();
        Ok(())
    }
    pub fn refresh(&mut self, focus: Option<&Path>) -> io::Result<()> {
        if let Some(m) = workspace::mount(&self.root) {
            self.request(&m, focus);
            return Ok(());
        }
        let focus = focus.or_else(|| self.selected()).map(Path::to_owned);
        let mut nodes = vec![];
        self.expanded.retain(|p| p.is_dir());
        // Snapshot before enumeration so a concurrent rename still triggers the next scan.
        let listed = std::iter::once(&self.root)
            .chain(&self.expanded)
            .map(|p| (p.clone(), stamp(p)))
            .collect();
        list(&self.root, 0, &self.expanded, &mut nodes)?;
        self.listed = listed;
        self.nodes = nodes;
        self.refresh_git();
        self.filter(focus);
        Ok(())
    }
    pub fn reveal(&mut self, path: &Path) -> io::Result<()> {
        if !path.starts_with(&self.root) {
            return self.refresh(None);
        }
        for p in path.ancestors().skip(1).take_while(|p| *p != self.root) {
            self.expanded.insert(p.to_owned());
        }
        self.refresh(Some(path))
    }
    pub fn step(&mut self, n: isize) {
        self.remote.focus = None;
        self.idx = self
            .idx
            .saturating_add_signed(n)
            .min(self.rows.len().saturating_sub(1));
        self.find.follow(self.idx);
    }
    pub fn down(&mut self) -> io::Result<Option<PathBuf>> {
        let Some(path) = self.selected().map(Path::to_owned) else {
            return Ok(None);
        };
        if self.selected_file().is_some() {
            return Ok(Some(path));
        }
        if self.expanded.insert(path.clone()) {
            self.refresh(Some(&path))?
        }
        if self
            .node(self.idx + 1)
            .is_some_and(|n| n.path.parent() == Some(&path))
        {
            self.step(1);
        }
        Ok(None)
    }
    pub fn up(&mut self) -> io::Result<()> {
        if let Some(p) = self.selected().map(Path::to_owned) {
            if self.expanded.remove(&p) {
                return self.refresh(Some(&p));
            }
            if let Some(parent) = p.parent()
                && parent != self.root
            {
                return self.refresh(Some(parent));
            }
        }
        if workspace::mount(&self.root).is_some_and(|m| m.root == self.root) {
            return Ok(());
        }
        if let Some(parent) = self.root.parent() {
            self.change_root(parent.to_owned())?;
        }
        Ok(())
    }
    pub fn root_here(&mut self) -> io::Result<()> {
        if let Some(node) = self.node(self.idx).filter(|n| n.dir) {
            self.change_root(node.path.clone())?;
        }
        Ok(())
    }
    fn change_root(&mut self, root: PathBuf) -> io::Result<()> {
        if let Some(m) = workspace::mount(&root) {
            m.ensure_dir(&root)?;
        }
        let mut next = Self::new(root, self.visible);
        next.show_ignored = self.show_ignored;
        next.show_hidden = self.show_hidden;
        next.refresh(Some(&self.root))?;
        next.clipboard = self.clipboard.take();
        *self = next;
        Ok(())
    }
    pub fn draw(&self, f: &mut Frame, rect: Rect, active: bool, path: &Path) {
        if rect.is_empty() {
            return;
        }
        let row = |y| Rect::new(rect.x, rect.y + y, rect.width, 1);
        let base = workspace::mount(&self.root).map_or_else(
            || PathBuf::from(std::env::var_os("HOME").unwrap()),
            |m| m.home.clone(),
        );
        let title = format!(
            " 󰉋  {}",
            crate::host::short(&workspace::display(&self.root), &base)
        );
        f.render_widget(
            clip(rich::clean(&title), rect.width, true)
                .fg(palette::SAPPHIRE)
                .bold(),
            row(0),
        );
        let height = rect.height.saturating_sub(1) as usize;
        let start = self
            .idx
            .saturating_sub(height / 2)
            .min(self.rows.len().saturating_sub(height));
        for (i, &index) in self.rows.iter().enumerate().skip(start).take(height) {
            let n = &self.nodes[index];
            let open = self.expanded.contains(&n.path);
            let text = self.find.names.label(i);
            let (glyph, color) = if n.dir {
                (if open { "" } else { "" }, palette::SAPPHIRE)
            } else {
                icon(text)
            };
            let mut line = Line::from(vec![
                " ".repeat(n.depth * 2 + 1).into(),
                (if !n.dir {
                    "  "
                } else if open {
                    "⏷ "
                } else {
                    "⏵ "
                })
                .fg(palette::OVERLAY1),
                format!("{glyph} ").fg(color),
            ]);
            for (symbol, color) in self.git.icons(&n.path) {
                line.push_span(format!("{symbol} ").fg(color));
            }
            let color = if n.path == path {
                palette::MINT
            } else if n.dir {
                palette::SAPPHIRE
            } else {
                palette::TEXT
            };
            self.find.label(&mut line, text, color, i, rect.width);
            if let Some((p, cut)) = &self.clipboard
                && *p == n.path
            {
                line.push_span(if *cut { "  ✂" } else { "  󰆏" }.fg(palette::PEACH))
            }
            let r = row((i - start + 1) as u16);
            if active && i == self.idx {
                f.buffer_mut()
                    .set_style(r, Style::default().bg(palette::SELECT_BG).bold());
            }
            f.render_widget(line, r);
        }
    }
}
pub fn check_destination(path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Destination already exists",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}
pub fn transfer(src: &Path, dest: &Path, cut: bool) -> io::Result<()> {
    check_destination(dest)?;
    let meta = src.symlink_metadata()?;
    if meta.is_dir()
        && fs::canonicalize(dest.parent().unwrap())?.starts_with(fs::canonicalize(src)?)
    {
        return Err(io::Error::other("Destination inside source"));
    }
    if cut {
        return fs::rename(src, dest);
    }
    if meta.is_symlink() {
        symlink(fs::read_link(src)?, dest)
    } else if meta.is_dir() {
        fs::create_dir(dest)?;
        for entry in fs::read_dir(src)? {
            let e = entry?;
            transfer(&e.path(), &dest.join(e.file_name()), false)?
        }
        fs::set_permissions(dest, meta.permissions())
    } else if meta.is_file() {
        let mut out = fs::File::create_new(dest)?;
        io::copy(&mut fs::File::open(src)?, &mut out)?;
        out.set_permissions(meta.permissions())
    } else {
        Err(io::Error::other("Not a regular file"))
    }
}
