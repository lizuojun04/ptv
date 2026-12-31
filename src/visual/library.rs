pub(crate) use preview::Key;
mod input;
mod preview;
use super::player;
use crate::{doc, palette, rich};
pub(super) use input::Media;
use input::{Download, local, web};
use lru::LruCache;
pub use preview::Preview;
use pt_render::{
    CellSize, Diagram, Document, Format, Kind, MediaId, Mode, Motion, Placement, Plugins, Renderer,
    Request, Status, Update, preview::Viewer,
};
use ratatui::prelude::*;
use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    ops::Range,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{Arc, mpsc},
};

#[derive(Clone, Hash, PartialEq, Eq)]
struct LayoutKey {
    source: Rc<str>,
    format: Option<Format>,
    dir: Rc<Path>,
    width: u16,
}
impl LayoutKey {
    fn new(text: &str, dir: &Path, width: u16) -> Self {
        Self {
            source: text.into(),
            format: None,
            dir: dir.into(),
            width,
        }
    }
}

mod view;
use view::Sizes;
pub(crate) use view::{Block, View};

struct Job {
    block: Weak<RefCell<View>>,
    remote: bool,
}
enum Reply {
    Size(Update),
    Finished(Update, Option<Arc<Media>>),
}
impl Reply {
    fn id(&self) -> MediaId {
        match self {
            Self::Size(u) | Self::Finished(u, _) => u.id(),
        }
    }
}
pub struct Library {
    pub renderer: Renderer,
    cache: LruCache<LayoutKey, Block>,
    sizes: Sizes,
    downloads: LruCache<Arc<str>, Download>,
    pending: HashMap<MediaId, Job>,
    tx: mpsc::Sender<Reply>,
    rx: mpsc::Receiver<Reply>,
    bytes: usize,
}
impl Library {
    #[cfg(test)]
    pub fn new(mode: Mode) -> Self {
        Self::configured(mode, Plugins::default())
    }
    pub fn configured(mode: Mode, plugins: Plugins) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            renderer: Renderer::new(mode)
                .with_footnote_returns()
                .with_plugins(plugins)
                .with_cell_size(CellSize::detect())
                .with_preview_key("m"),
            cache: LruCache::unbounded(),
            sizes: LruCache::new(2048.try_into().unwrap()),
            downloads: LruCache::new(256.try_into().unwrap()),
            pending: HashMap::new(),
            tx,
            rx,
            bytes: 0,
        }
    }
    pub fn resize_cells(&mut self) -> bool {
        let size = CellSize::detect();
        if self.renderer.cell_size() == size {
            return false;
        }
        self.renderer = self.renderer.clone().with_cell_size(size);
        for (_, block) in self.cache.iter() {
            block.borrow_mut().cached = None;
        }
        self.cache.clear();
        self.bytes = 0;
        true
    }

    pub fn open(&mut self, text: &str, width: u16, dir: &Path) -> Block {
        if !doc::Doc::may_contain_media(text) || !self.renderer.plugins().may_have_visual(text) {
            let doc = self.renderer.render(text, width, dir.to_string_lossy());
            if doc.media().is_empty() {
                return View::markdown(doc, dir, &mut self.sizes);
            }
            return self.remember(LayoutKey::new(text, dir, width), doc);
        }
        self.layout(LayoutKey::new(text, dir, width))
    }

    pub fn open_as(&mut self, format: Format, text: &str, width: u16, dir: &Path) -> Block {
        self.layout(LayoutKey {
            format: Some(format),
            ..LayoutKey::new(text, dir, width)
        })
    }

    fn layout(&mut self, key: LayoutKey) -> Block {
        if let Some(view) = self.cache.get(&key)
            && view.borrow().fresh()
        {
            return view.clone();
        }
        let doc = if let Some(format) = key.format {
            self.renderer
                .render_as(format, &*key.source, key.width, key.dir.to_string_lossy())
        } else {
            self.renderer
                .render(&*key.source, key.width, key.dir.to_string_lossy())
        };
        self.remember(key, doc)
    }
    // Reflow retained syntax highlighting and rasters in place. A split sharing
    // the previous width must keep its own geometry.
    pub fn reflow(&mut self, block: &mut Block, width: u16, dir: &Path) {
        let view = block.borrow();
        let Some(doc) = &view.document else { return };
        if doc.width() == width {
            return;
        }
        if Rc::strong_count(block) > 1 + usize::from(view.cached.is_some()) {
            let mut key = view
                .cached
                .clone()
                .unwrap_or_else(|| LayoutKey::new(doc.source(), dir, width));
            key.width = width;
            // Creating the new layout can evict this view from the cache.
            drop(view);
            *block = self.layout(key);
            return;
        }
        drop(view);
        let mut view = block.borrow_mut();
        if let Some(mut key) = view.cached.take() {
            self.cache.pop(&key);
            key.width = width;
            if let Some(next) = self.cache.get(&key)
                && next.borrow().fresh()
            {
                self.bytes -= view.cost;
                drop(view);
                *block = next.clone();
                return;
            }
            if let Some(stale) = self.cache.put(key.clone(), block.clone()) {
                let mut old = stale.borrow_mut();
                old.cached = None;
                self.bytes -= old.cost;
            }
            view.cached = Some(key);
        }
        view.requested = 0..0;
        view.document.as_mut().unwrap().resize(width);
    }
    fn remember(&mut self, key: LayoutKey, doc: Document) -> Block {
        let block = View::markdown(doc, &key.dir, &mut self.sizes);
        if block.borrow().has_media() {
            block.borrow_mut().cached = Some(key.clone());
            if let Some(old) = self.cache.put(key, block.clone()) {
                let mut old = old.borrow_mut();
                old.cached = None;
                self.bytes -= old.cost;
            }
            self.trim();
        }
        block
    }
    fn trim(&mut self) {
        while self.cache.len() > 256 || self.cache.len() > 1 && self.bytes > 160 * 1024 * 1024 {
            let (_, old) = self.cache.pop_lru().unwrap();
            let mut old = old.borrow_mut();
            old.cached = None;
            self.bytes -= old.cost;
        }
    }
    pub fn invalidate_asset(&mut self, path: &Path) {
        let old: Vec<_> = self
            .cache
            .iter()
            .filter_map(|(k, b)| b.borrow().assets().any(|p| p == path).then_some(k.clone()))
            .collect();
        for k in old {
            if let Some(view) = self.cache.pop(&k) {
                self.bytes -= view.borrow().cost;
                view.borrow_mut().cached = None;
            }
        }
    }
    pub fn busy(&self) -> bool {
        !self.pending.is_empty()
    }
    pub fn fill(&mut self, block: &Block, dir: &Path, rows: Range<usize>) {
        let view = block.borrow();
        if !view.has_media()
            || (view.requested.start <= rows.start && view.requested.end >= rows.end)
        {
            return;
        }
        let doc = view.document.as_ref().unwrap();
        let mut queued = true;
        for req in doc.pending(rows.clone()) {
            queued &= self.schedule(req, block, dir);
        }
        if queued {
            drop(view);
            block.borrow_mut().requested = rows;
        }
    }
    fn schedule(&mut self, request: Request, block: &Block, dir: &Path) -> bool {
        let id = request.id();
        if self.pending.contains_key(&id) {
            return true;
        }
        let remote = request.kind() == Kind::Picture && web(request.source());
        if self.pending.values().filter(|j| j.remote == remote).count() >= 4 {
            return false;
        }
        let download = remote.then(|| {
            self.downloads
                .get_or_insert(Arc::from(request.source()), Default::default)
                .clone()
        });
        self.pending.insert(
            id,
            Job {
                block: Rc::downgrade(block),
                remote,
            },
        );
        let tx = self.tx.clone();
        let dir = dir.to_path_buf();
        std::thread::spawn(move || {
            let measured = |update| {
                let _ = tx.send(Reply::Size(update));
            };
            let (update, file) = match std::panic::catch_unwind(|| {
                input::load(&request, &dir, download, measured)
            }) {
                Ok(Ok(result)) => result,
                Ok(Err(msg)) => (request.failed(msg), None),
                Err(_) => (request.failed("[Render failed]"), None),
            };
            let _ = tx.send(Reply::Finished(update, file));
        });
        true
    }
    pub fn poll(&mut self) -> bool {
        let mut batches = HashMap::new();
        let mut redraw = false;
        while let Ok(reply) = self.rx.try_recv() {
            let id = reply.id();
            let Some(job) = self.pending.get(&id) else {
                continue;
            };
            let target = job.block.upgrade();
            if matches!(&reply, Reply::Finished(..)) {
                self.pending.remove(&id);
                redraw = true;
            }
            if let Some(block) = target {
                let (_, batch) = batches
                    .entry(Rc::as_ptr(&block))
                    .or_insert_with(|| (block, vec![]));
                batch.push(reply);
            }
        }
        for (block, batch) in batches.into_values() {
            let mut view = block.borrow_mut();
            let before = view.cost;
            redraw |= view.apply(batch, &mut self.sizes);
            if view.cached.is_some() {
                self.bytes += view.cost - before;
            }
        }
        self.trim();
        redraw
    }
}

#[cfg(test)]
mod tests;
