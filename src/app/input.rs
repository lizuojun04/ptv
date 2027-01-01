use super::*;
use crossterm::event::KeyCode;
impl App {
    fn prefix(&mut self, s: &str) {
        self.prefix = s.into();
        self.since = Instant::now()
    }
    pub(super) fn select(&mut self, n: isize) {
        self.selection_before = Some(self.page().reader);
        let count = self.doc().blocks.len();
        self.page_mut().reader.step(n, count)
    }
    fn scroll(&mut self, n: isize) {
        let doc = &self.docs[&self.id()];
        let p = self.pages.get_mut(&self.win).unwrap();
        p.viewport(doc, &mut self.library).scroll(n);
    }
    fn toggle_tree(&mut self) -> io::Result<()> {
        self.tree.visible = !self.tree.visible;
        if self.tree.visible {
            let path = self.doc().path.clone();
            if self.id() == 0 {
                self.tree.refresh(None)?
            } else {
                self.tree.reveal(&path)?
            }
            self.focus(Focus::Tree)
        } else if matches!(self.focus, Focus::Tree | Focus::Hosts) {
            self.focus(Focus::Page(self.win))
        }
        Ok(())
    }
    pub(super) fn toggle_outline(&mut self) {
        self.outline.visible = !self.outline.visible;
        if self.outline.visible {
            self.focus(Focus::Outline)
        } else if self.focus == Focus::Outline {
            self.focus(Focus::Page(self.win))
        }
    }
    pub fn key(&mut self, k: KeyEvent) -> io::Result<()> {
        self.selection_before = None;
        self.paint_files = false;
        let key = k.code;
        if let Some(help) = &mut self.help {
            if !help.key(key) {
                self.help = None;
            }
            return Ok(());
        }
        if self.editing() {
            return self.editor.as_mut().unwrap().key(k);
        }
        if self.interrupt_host(k) {
            return Ok(());
        }
        if self.hive_key(key) {
            return Ok(());
        }
        self.notice.clear();
        if self.remote.as_ref().is_some_and(|r| r.panel) {
            return self.conflict_key(key);
        }
        if self.prompt.is_none() && self.manager_key(k) {
            return Ok(());
        }
        if k.modifiers.contains(Mods::ALT)
            && let Char(dir @ ('h' | 'j' | 'k' | 'l')) = key
            && self.prompt.is_none()
            && self.picker.is_none()
            && self.hints.is_none()
            && self.preview.is_none()
        {
            self.prefix.clear();
            self.repeat = 0;
            self.move_to(dir);
            return Ok(());
        }
        if self.focus == Focus::Finder {
            self.finder.as_mut().unwrap().panel.key(k);
            return Ok(());
        }
        if self.focus == Focus::Tree && self.tree.finding() {
            self.tree.find_key(k);
            self.paint_files = true;
            return Ok(());
        }
        if matches!(self.focus, Focus::Page(_)) && self.page().finding() {
            self.page_mut().find_key(k);
            return Ok(());
        }
        if self.remote.is_some()
            && ((key == Char('E') && k.modifiers.contains(Mods::CONTROL))
                || (key == Char('e') && k.modifiers.contains(Mods::CONTROL | Mods::SHIFT)))
        {
            if self.editor_file() != self.root() {
                self.action = Some(Action::RemoteEditor)
            }
            return Ok(());
        }
        if let Some(hints) = self.hints.take() {
            self.hint_key(hints, k);
            return Ok(());
        }
        if (key == Tab || key == Char('i') && k.modifiers.contains(Mods::CONTROL))
            && self.preview.as_ref().is_some_and(Preview::forward_empty)
            && !self.page().jumps.forward.is_empty()
        {
            self.travel(true);
            return Ok(());
        }
        if self.preview.is_some() && key == Char('F') {
            self.start_hints();
            return Ok(());
        }
        if let Some(v) = &mut self.preview {
            if key == Char('e') && k.modifiers.contains(Mods::CONTROL) {
                self.preview = None;
                self.action = Some(Action::Editor)
            } else if !v.key(k) {
                self.preview = None
            }
            return Ok(());
        }
        if self.prompt.is_some() {
            return self.prompt_key(k);
        }
        if let Some(path) = self.picker.take() {
            if let Char(c) = key
                && let Some((i, _)) = Self::windows()
                    .enumerate()
                    .find(|(_, x)| *x == c.to_ascii_lowercase())
                && let Some(w) = self.pages.keys().nth(i).copied()
            {
                self.focus(Focus::Page(w));
                return self.open(&path, 0);
            }
            return Ok(());
        }
        let prefix = std::mem::take(&mut self.prefix);
        let count = std::mem::take(&mut self.repeat);
        let n = count.max(1) as isize;
        match prefix.as_str() {
            " " => {
                match key {
                    Char('c') if self.remote.is_some() => {
                        self.remote.as_mut().unwrap().dismissed = false;
                        self.host_tick();
                    }
                    Char('E') if self.remote.is_some() && self.editor_file() != self.root() => {
                        self.action = Some(Action::RemoteEditor)
                    }
                    Char('l') if self.focus == Focus::Tree => {
                        self.tree.clear_find();
                        self.paint_files = true;
                    }
                    Char('l') if matches!(self.focus, Focus::Page(_)) => {
                        self.page_mut().clear_find()
                    }
                    Char('h') => self.focus_hosts()?,
                    Char('e') => self.toggle_tree()?,
                    Char('o') => self.toggle_outline(),
                    Char('f') => self.prefix(" f"),
                    Char('j' | 'k') => {
                        let pos = self.docs.keys().position(|&id| id == self.id()).unwrap();
                        let step = if key == Char('j') {
                            1
                        } else {
                            self.docs.len() - 1
                        };
                        let i = (pos + step) % self.docs.len();
                        let id = *self.docs.keys().nth(i).unwrap();
                        self.tab(id)
                    }
                    Char('w' | 'x') if self.id() != 0 => self.close_doc(self.id()),
                    _ => (),
                }
                return Ok(());
            }
            "c" if self.focus == Focus::Tree => {
                if let Char(c) = key
                    && let Some(text) = self.tree.path_text(c)
                {
                    self.copy(&text)
                }
                return Ok(());
            }
            " f" => {
                use external::picker::Find;
                self.action = match key {
                    Char('f') => Some(Action::Find(Find::Files)),
                    Char('b') => Some(Action::Find(Find::Buffers)),
                    Char('l') => Some(Action::Find(Find::Text)),
                    Char('a') if self.doc().anchors.entries().is_empty() => {
                        self.notice = "No anchors".into();
                        None
                    }
                    Char('a') => Some(Action::Find(Find::Anchors)),
                    _ => None,
                };
                return Ok(());
            }
            "^W" => {
                match key {
                    Char('v') => self.split(true),
                    Char('s') => self.split(false),
                    Char(dir @ ('H' | 'J' | 'K' | 'L')) => {
                        self.layout.move_to_edge(self.win, dir);
                        self.focus(Focus::Page(self.win));
                    }
                    Char(dir @ ('h' | 'j' | 'k' | 'l')) => self.move_to(dir),
                    Char('w') => {
                        let w = self
                            .pages
                            .keys()
                            .find(|&&w| w > self.win)
                            .or_else(|| self.pages.keys().next())
                            .copied()
                            .unwrap();
                        self.focus(Focus::Page(w))
                    }
                    Char('c' | 'q') => match self.focus {
                        Focus::Tree | Focus::Hosts => self.toggle_tree()?,
                        Focus::Outline => self.toggle_outline(),
                        _ => self.close_win(),
                    },
                    Char('o') => {
                        self.layout = Layout::Leaf(self.win);
                        self.pages.retain(|&id, _| id == self.win);
                        self.tree.visible = false;
                        self.outline.visible = false;
                        self.focus = Focus::Page(self.win)
                    }
                    _ => (),
                }
                return Ok(());
            }
            "z" if key == Char('z') => {
                let p = self.pages.get_mut(&self.win).unwrap();
                p.viewport(&self.docs[&p.id], &mut self.library).center();
                return Ok(());
            }
            "g" if key == Char('g') => {
                match self.focus {
                    Focus::Tree => self.tree.step(isize::MIN),
                    Focus::Outline => self.outline.idx = 0,
                    _ => {
                        let i = self.doc().blocks.at_line(n as usize);
                        self.page_mut().reader.jump(i)
                    }
                }
                return Ok(());
            }
            _ => (),
        }
        if matches!(self.focus, Focus::Page(_))
            && self.page().reader.origin().is_none()
            && (key == Tab
                || (k.modifiers.contains(Mods::CONTROL) && matches!(key, Char('i' | 'o'))))
        {
            self.travel(key != Char('o'));
            return Ok(());
        }
        if k.modifiers.contains(Mods::CONTROL) {
            match key {
                Char('w') => self.prefix("^W"),
                Char('e') if self.id() != 0 || self.tree.selected_file().is_some() => {
                    let path = self.editor_file().to_owned();
                    if !self.fetch(&path, workspace::Destination::Editor)? {
                        self.action = Some(Action::Editor)
                    }
                }
                Char('c') => self.exit = true,
                Char('r')
                    if matches!(self.focus, Focus::Page(_))
                        && self.page().reader.cursor().is_some() =>
                {
                    self.block_key('r')?
                }
                Char('r') => self.refresh(),
                Char('u' | 'd' | 'b' | 'f') => self.page_key(key, n, count)?,
                _ => (),
            }
            return Ok(());
        }
        match key {
            Char(' ') => self.prefix(" "),
            Char('?') => self.help = Some(help::Help::default()),
            Char('Q') => self.exit = true,
            _ if self.focus == Focus::Hosts => self.hosts_key(key)?,
            Char('g') => {
                self.prefix("g");
                self.repeat = count
            }
            Char(d @ '0'..='9') => {
                self.repeat = count
                    .saturating_mul(10)
                    .saturating_add((d as u8 - b'0') as usize)
                    .min(1_000_000)
            }
            Char(c @ ('d' | 'y' | 'p' | 'u' | 'r'))
                if k.modifiers.is_empty()
                    && matches!(self.focus, Focus::Page(_))
                    && self.page().reader.cursor().is_some() =>
            {
                self.block_key(c)?
            }
            _ => match self.focus {
                Focus::Page(_) => self.page_key(key, n, count)?,
                Focus::Tree => self.tree_key(key, n)?,
                Focus::Outline => self.outline_key(key, n),
                Focus::Hosts | Focus::Finder => unreachable!(),
            },
        }
        Ok(())
    }
    fn page_key(&mut self, key: KeyCode, n: isize, count: usize) -> io::Result<()> {
        let h = self.page().rect.height.max(2) as isize;
        let selection = self.page().reader.cursor().is_some();
        let id = self.id();
        match key {
            Char('/') if id != 0 && !self.doc().media => self.page_mut().begin_find(),
            Char('n' | 'N') if self.page().has_search() => {
                self.page_mut().find_next(key == Char('N'), n as usize)
            }
            Char('F') if self.page().reader.origin().is_none() => self.start_hints(),
            Char('v' | 'q') | Esc if self.page().reader.origin().is_some() => {
                self.page_mut().reader.collapse();
            }
            Char('v') if self.doc().selectable() => {
                if !selection && !self.page_mut().select_hit() {
                    let page = self.pages.get_mut(&self.win).unwrap();
                    page.viewport(&self.docs[&page.id], &mut self.library)
                        .select_first();
                }
                self.page_mut().reader.start_visual();
            }
            Char('q') | Esc if selection => self.page_mut().reader.read(),
            Char('q') => self.close_win(),
            Char('z') if selection => self.prefix("z"),
            Char('j') | Down if selection => self.select(n),
            Char('k') | Up if selection => self.select(-n),
            Enter => {
                if !self
                    .pages
                    .get_mut(&self.win)
                    .unwrap()
                    .toggle_details(&self.docs[&id])
                {
                    self.scroll(n)
                }
            }
            Char('h') | Left => self.page_mut().pan_sheet(-n),
            Char('l') | Right => self.page_mut().pan_sheet(n),
            Char('w')
                if matches!(
                    self.doc().format(),
                    Some(pt_render::Format::Csv | pt_render::Format::Tsv)
                ) =>
            {
                self.page_mut().table_mode()
            }
            Char('s') if self.id() != 0 => self.preview = self.page().file_source(self.doc()),
            Char('j') | Down => self.scroll(n),
            Char('k') | Up => self.scroll(-n),
            Char('u') => self.scroll(-n * (h / 2)),
            Char('d') => self.scroll(n * (h / 2)),
            Char('b') | PageUp => self.scroll(-n * h),
            Char('f') | PageDown => self.scroll(n * h),
            Char('G') if count != 0 => {
                let i = self.doc().blocks.at_line(count);
                self.page_mut().reader.jump(i)
            }
            Char('G') => {
                let p = self.pages.get_mut(&self.win).unwrap();
                let doc = &self.docs[&p.id];
                if selection {
                    p.reader.select_to(doc.blocks.len() - 1)
                } else {
                    p.viewport(doc, &mut self.library).end()
                }
            }
            Char('i' | 'o' | 'O') if self.page().reader.origin().is_some() => {
                self.notice = "v to return to one block · i edit · o/O insert".into()
            }
            Char(c @ ('o' | 'O'))
                if selection
                    && self.doc().selectable()
                    && !matches!(
                        self.doc().format(),
                        Some(pt_render::Format::Svg | pt_render::Format::Mermaid)
                    ) =>
            {
                self.start_edit(Some(if c == 'o' {
                    Insert::Below
                } else {
                    Insert::Above
                }))?
            }
            Char('i') if self.doc().selectable() => {
                if selection {
                    self.start_edit(None)?
                } else if !self.page_mut().select_hit() {
                    self.page_mut().select_middle()
                }
            }
            Char('i') => self.notice = "Ctrl+E  Open in $EDITOR".into(),
            Char('m') if self.id() != 0 => {
                self.preview = self.page().media(self.doc(), &self.library.renderer);
                if self.preview.is_none() {
                    self.notice = "No preview in this document".into()
                }
            }
            Char('y') => {
                if let Some(text) = self.page().snippet() {
                    self.copy(&text)
                }
            }
            _ => (),
        }
        Ok(())
    }
    fn tree_key(&mut self, key: KeyCode, n: isize) -> io::Result<()> {
        if key == Char('/') || self.tree.has_search() && matches!(key, Char('n' | 'N')) {
            match key {
                Char('/') => self.tree.begin_find(),
                _ => self.tree.find_next(key == Char('N'), n as usize),
            }
            self.paint_files = true;
            return Ok(());
        }
        let p = self.tree.selected().map(Path::to_owned);
        match key {
            Esc | Char('q') => self.toggle_tree()?,
            Char('j') | Down => self.tree.step(n),
            Char('k') | Up => self.tree.step(-n),
            Char('G') => self.tree.step(isize::MAX),
            Char('h') | Left => self.tree.up()?,
            Char('s') => self.tree.root_here()?,
            Char('I') => self.tree.toggle_ignored(),
            Char('.') => self.tree.toggle_hidden(),
            Char('Y' | 'X') => {
                self.tree.clipboard = None;
                self.notice.clear();
            }
            Char('c') => self.prefix("c"),
            Char('l' | 'o') | Enter | Right => {
                if let Some(path) = self.tree.down()? {
                    if self.pages.len() > 1 {
                        self.picker = Some(path)
                    } else {
                        self.open(&path, 0)?
                    }
                }
            }
            Char('a') => {
                self.prompt = Some((Prompt::Create(self.tree.target().into()), String::new()))
            }
            Char('p') => {
                if let Some((src, cut)) = self.tree.clipboard.clone() {
                    let dir = self.tree.target().to_owned();
                    let dst = dir.join(src.file_name().unwrap());
                    if self.tree.contains(&dst) {
                        self.prompt = Some((Prompt::Paste(src, cut, dir), tree::name(&dst)))
                    } else {
                        self.transfer(src, dst, cut)?
                    }
                }
            }
            _ => {
                if let Some(path) = p {
                    match key {
                        Char('y' | 'x') => {
                            let cut = key == Char('x');
                            self.tree.clipboard = Some((path, cut));
                            self.notice = if cut {
                                "Cut · p paste · X cancel"
                            } else {
                                "Copied · p paste · Y cancel"
                            }
                            .into()
                        }
                        Char('r') => {
                            let name = tree::name(&path);
                            self.prompt = Some((Prompt::Rename(path), name))
                        }
                        Char('d' | 'D') => {
                            self.prompt = Some((Prompt::Delete(path), String::new()))
                        }
                        _ => (),
                    }
                }
            }
        }
        Ok(())
    }
    fn transfer(&mut self, src: PathBuf, dest: PathBuf, cut: bool) -> io::Result<()> {
        if self.remote.is_some() {
            return self.queue_change(crate::workspace::Operation::Move(src, dest, cut));
        }
        tree::transfer(&src, &dest, cut)?;
        if cut {
            self.moved_files(&src, &dest)?;
            self.tree.clipboard = None
        }
        self.tree.refresh(Some(&dest))
    }
    pub(super) fn moved_files(&mut self, src: &Path, dest: &Path) -> io::Result<()> {
        for (&id, doc) in &mut self.docs {
            if let Ok(tail) = doc.path.strip_prefix(src) {
                let target = if tail.as_os_str().is_empty() {
                    dest.to_owned()
                } else {
                    dest.join(tail)
                };
                let next = Doc::load(target)?;
                if next.text != doc.text {
                    self.histories.remove(&id);
                }
                for page in self.pages.values_mut() {
                    page.moved(id, doc, &next);
                    if page.id == id {
                        page.reset();
                    }
                }
                *doc = next;
            }
        }
        self.outline.reset();
        self.track_heading();
        Ok(())
    }
    fn prompt_key(&mut self, k: KeyEvent) -> io::Result<()> {
        let (what, text) = self.prompt.as_mut().unwrap();
        let confirm = matches!(
            what,
            Prompt::Delete(_)
                | Prompt::Host(windows::Command::Delete(..) | windows::Command::Disconnect(_))
        );
        match k.code {
            Char('y' | 'Y') if confirm => {}
            key if key == Esc || confirm => {
                self.prompt = None;
                return Ok(());
            }
            Char('u') if k.modifiers.contains(Mods::CONTROL) => {
                text.clear();
                return Ok(());
            }
            Char(c) => {
                text.push(c);
                return Ok(());
            }
            Backspace => {
                text.pop();
                return Ok(());
            }
            Enter
                if !text.is_empty()
                    || matches!(what, Prompt::Host(windows::Command::Rename(..))) => {}
            _ => return Ok(()),
        }
        let (op, text) = self.prompt.take().unwrap();
        match op {
            Prompt::Host(cmd) => self.hosts_command(cmd, text)?,
            Prompt::Rename(p) => {
                let dest = p.parent().unwrap().join(text);
                self.transfer(p, dest, true)?
            }
            Prompt::Paste(p, cut, dir) => self.transfer(p, dir.join(text), cut)?,
            Prompt::Create(dir) => {
                let dst = dir.join(&text);
                if self.remote.is_some() {
                    return self.queue_change(crate::workspace::Operation::Create(
                        dst,
                        text.ends_with('/'),
                    ));
                }
                tree::check_destination(&dst)?;
                if text.ends_with('/') {
                    fs::create_dir_all(&dst)?
                } else {
                    fs::create_dir_all(dst.parent().unwrap())?;
                    fs::File::create_new(&dst)?;
                }
                self.tree.reveal(&dst)?
            }
            Prompt::Delete(path) => {
                if self.remote.is_some() {
                    return self.queue_change(crate::workspace::Operation::Delete(path));
                }
                if path.is_symlink() || !path.is_dir() {
                    fs::remove_file(&path)?
                } else {
                    fs::remove_dir_all(&path)?
                }
                let removed = self
                    .docs
                    .iter()
                    .filter_map(|(&id, d)| d.path.starts_with(&path).then_some(id))
                    .collect::<Vec<_>>();
                for id in removed {
                    self.close_doc(id)
                }
                self.tree.refresh(None)?;
            }
        }
        Ok(())
    }
    pub fn windows() -> impl Iterator<Item = char> {
        "abcdefghijklmnopqrstuvwxyz1234567890".chars()
    }
}
