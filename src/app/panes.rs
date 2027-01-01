use super::*;
use external::picker::{Find, Panel};
use std::task::Poll;

pub(super) struct Finder {
    pub panel: Panel,
    owner: usize,
    back: Focus,
    anchors: Option<usize>,
}

impl App {
    pub(super) fn focus(&mut self, f: Focus) {
        let win = match f {
            Focus::Page(w) => w,
            Focus::Finder => self.finder.as_ref().unwrap().owner,
            _ => self.win,
        };
        if self.pages[&win].id != self.id() {
            self.outline.reset()
        }
        self.win = win;
        self.previous = None;
        self.focus = f;
        if f == Focus::Outline {
            self.outline.origin = None;
            self.track_heading()
        }
    }

    pub(super) fn move_to(&mut self, dir: char) {
        // Include the divider so even a collapsed Hosts header touches the first page.
        let hosts = if self.sidebar.is_some() {
            Rect::new(0, 0, self.left.width, self.file_area.y)
        } else {
            Rect::default()
        };
        let finder = self
            .finder
            .as_ref()
            .map(|f| f.panel.rect())
            .unwrap_or_default();
        let side = [
            (Focus::Hosts, hosts),
            (Focus::Tree, self.file_area),
            (Focus::Outline, self.right),
            (Focus::Finder, finder),
        ];
        let panes = self
            .pages
            .iter()
            .map(|(&i, p)| (Focus::Page(i), p.rect))
            .chain(side);
        let Some((_, area)) = panes.clone().find(|(f, _)| *f == self.focus) else {
            return;
        };
        // When multiple panes share an edge, reversing direction retraces the last move.
        if let Some(next) = layout::adjacent(area, self.previous, panes, dir) {
            let from = self.focus;
            self.focus(next);
            self.previous = Some(from);
        }
    }

    pub fn finder_focused(&self) -> bool {
        self.focus == Focus::Finder && !self.remote.as_ref().is_some_and(|r| r.panel)
    }

    pub fn finder_cursor(&self) -> Option<ratatui::layout::Position> {
        self.finder
            .as_ref()
            .filter(|_| self.finder_focused())?
            .panel
            .cursor()
    }

    pub fn start_finder(&mut self, kind: Find) -> io::Result<()> {
        let anchors = (kind == Find::Anchors).then_some(self.id());
        let file = if anchors.is_some() {
            &self.doc().path
        } else {
            self.editor_file()
        };
        let mut area = self.page().rect;
        if let Some(finder) = &self.finder
            && finder.owner == self.win
        {
            area = area.union(finder.panel.rect());
        }
        let panel = external::picker::start(
            kind,
            self.root(),
            file,
            self.docs
                .values()
                .filter(|d| d.stamp.is_some())
                .map(|d| d.path.as_path()),
            &self.doc().anchors,
            area,
        )?;
        self.finder = Some(Finder {
            panel,
            owner: self.win,
            back: self.focus,
            anchors,
        });
        self.focus(Focus::Finder);
        Ok(())
    }

    pub(super) fn dismiss_finder(&mut self) {
        if let Some(finder) = self.finder.take()
            && self.focus == Focus::Finder
        {
            self.focus(match finder.back {
                Focus::Tree | Focus::Hosts if self.tree.visible => finder.back,
                Focus::Outline if self.outline.visible => Focus::Outline,
                _ => Focus::Page(self.win),
            });
        }
    }

    pub(super) fn layout_finder(&mut self) {
        let Some(finder) = &mut self.finder else {
            return;
        };
        let Some(page) = self.pages.get_mut(&finder.owner) else {
            self.dismiss_finder();
            return;
        };
        if finder
            .anchors
            .is_some_and(|doc| !self.docs.contains_key(&doc))
        {
            self.dismiss_finder();
            return;
        }
        if let Err(e) = finder.panel.resize(page.rect) {
            self.dismiss_finder();
            self.notice = e.to_string();
        } else {
            page.rect.height -= finder.panel.rect().height;
        }
    }

    pub(super) fn poll_finder(&mut self) -> io::Result<bool> {
        let focused = self.finder_focused();
        let Some(finder) = &mut self.finder else {
            return Ok(false);
        };
        let mut paint = false;
        let Poll::Ready(result) = finder.panel.poll(&mut paint)? else {
            self.grid_dirty |= paint && focused;
            return Ok(paint && !focused);
        };
        let Some(choice) = result else {
            self.dismiss_finder();
            return Ok(true);
        };
        let finder = self.finder.take().unwrap();
        self.focus(Focus::Page(finder.owner));
        match choice {
            external::Choice::File(p, line) => self.open(&p, line)?,
            external::Choice::Anchor(id) => {
                if let Some(doc) = finder.anchors
                    && doc != self.id()
                {
                    self.tab(doc);
                }
                let idx = self
                    .doc()
                    .anchors
                    .find(&id)
                    .ok_or_else(|| io::Error::other("Anchor no longer available"))?;
                self.go_anchor(idx);
            }
        }
        Ok(true)
    }
}
