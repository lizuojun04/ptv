use super::*;

pub(super) struct Slot {
    index: usize,
    path: Option<PathBuf>,
    stamp: Option<doc::Stamp>,
    measured: bool,
    pub(super) file: Option<Arc<Media>>,
}

pub(crate) type Block = Rc<RefCell<View>>;
pub(crate) struct View {
    pub document: Option<Document>,
    plain: rich::Lines,
    pub(super) slots: HashMap<MediaId, Slot>,
    pub(super) requested: Range<usize>,
    pub(super) cached: Option<LayoutKey>,
    pub(super) cost: usize,
}
impl View {
    pub fn plain(lines: rich::Lines) -> Block {
        Rc::new(RefCell::new(Self {
            document: None,
            plain: lines,
            slots: HashMap::new(),
            requested: 0..0,
            cached: None,
            cost: 0,
        }))
    }
    pub(super) fn markdown(mut document: Document, dir: &Path, sizes: &mut Sizes) -> Block {
        let mut slots = HashMap::new();
        let mut headers = Vec::new();
        for (index, d) in document.media().iter().enumerate() {
            if d.status() != Status::Pending {
                continue;
            }
            slots.entry(d.id()).or_insert_with(|| {
                let path = (d.kind() == Kind::Picture)
                    .then(|| local(dir, d.source()))
                    .flatten();
                let stamp = path.as_deref().and_then(doc::stamp);
                let mut measured = stamp.is_none();
                if let (Some(p), Some(version)) = (&path, stamp) {
                    let req = d.request();
                    let size = sizes.get(&version).copied().or_else(|| {
                        if req.motion() == Some(Motion::Video) || !p.is_file() {
                            return None;
                        }
                        let size = image::ImageReader::open(p)
                            .ok()?
                            .with_guessed_format()
                            .ok()?
                            .into_dimensions()
                            .ok()?;
                        sizes.put(version, size);
                        Some(size)
                    });
                    if let Some((w, h)) = size
                        && let Some(header) = req.dimensions(w, h)
                    {
                        headers.push(header);
                        measured = true;
                    }
                }
                Slot {
                    index,
                    path,
                    stamp,
                    measured,
                    file: None,
                }
            });
        }
        if !headers.is_empty() {
            document.apply(headers);
        }
        Rc::new(RefCell::new(Self {
            document: Some(document),
            plain: vec![],
            requested: 0..0,
            cached: None,
            slots,
            cost: 0,
        }))
    }
    pub(super) fn apply(&mut self, batch: Vec<Reply>, sizes: &mut Sizes) -> bool {
        let mut updates = Vec::with_capacity(batch.len());
        let mut completed = Vec::new();
        for reply in batch {
            let id = reply.id();
            let slot = self.slots.get_mut(&id).unwrap();
            match reply {
                Reply::Size(_) if slot.measured && slot.path.is_some() => continue,
                Reply::Size(update) => updates.push(update),
                Reply::Finished(update, file) => {
                    slot.file = file;
                    updates.push(update);
                    completed.push(id);
                }
            }
            slot.measured = true;
        }
        let doc = self.document.as_mut().unwrap();
        let changed = doc.apply(updates);
        for id in completed {
            let slot = &self.slots[&id];
            let d = &doc.media()[slot.index];
            if let Some(v) = d.viewer() {
                let (w, h) = v.dimensions();
                if let Some(version) = slot.stamp {
                    sizes.put(version, (w, h));
                }
                self.cost += w as usize * h as usize * 4;
            } else if let Some(rows) = d.text() {
                self.cost += rows.iter().map(|l| l.spans.len() * 96).sum::<usize>();
            }
        }
        if changed {
            self.requested = 0..0
        }
        changed
    }
    pub fn lines(&self) -> &rich::Lines {
        self.document.as_ref().map_or(&self.plain, Document::lines)
    }
    pub fn height(&self) -> usize {
        self.lines().len().max(1)
    }
    pub fn assets(&self) -> impl Iterator<Item = &PathBuf> {
        self.slots.values().filter_map(|s| s.path.as_ref())
    }
    pub fn error(&self, rows: Range<usize>) -> Option<&'static str> {
        self.document
            .as_ref()?
            .visible(rows)
            .find_map(|d| match d.status() {
                Status::Failed(reason) => Some(reason),
                _ => None,
            })
    }
    pub fn has_media(&self) -> bool {
        !self.slots.is_empty()
    }
    pub fn measuring(&self, rows: Range<usize>) -> Option<usize> {
        if !self.has_media() {
            return None;
        }
        self.document
            .as_ref()?
            .visible(rows)
            .filter(|d| self.slots.get(&d.id()).is_some_and(|s| !s.measured))
            .filter_map(|d| d.lines_in_row().map(|r| r.start))
            .min()
    }
    pub(super) fn fresh(&self) -> bool {
        self.slots
            .values()
            .all(|s| s.path.as_deref().is_none_or(|p| doc::stamp(p) == s.stamp))
    }
}

pub(super) type Sizes = LruCache<doc::Stamp, (u32, u32)>;
