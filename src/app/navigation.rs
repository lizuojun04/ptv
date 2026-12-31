use super::*;
use crate::page::{Anchor, Hints, Jump};
use pt_render::navigation::{self, Target};
use std::process::{Command, Stdio};

enum Location {
    Entry(usize),
    Line(usize),
}

fn resolve(doc: &Doc, id: &str) -> io::Result<Location> {
    if id.is_empty() {
        return Ok(Location::Line(1));
    }
    if let Some(i) = doc.anchors.find(id) {
        return Ok(Location::Entry(i));
    }
    if id.eq_ignore_ascii_case("top") {
        return Ok(Location::Line(1));
    }
    if let Some(lines) = navigation::line_range(id) {
        let last = doc.blocks.last().unwrap();
        let end = last.line
            + doc.text[last.bytes.start..]
                .lines()
                .count()
                .saturating_sub(1);
        if *lines.end() <= end {
            return Ok(Location::Line(*lines.start()));
        }
    }
    Err(io::Error::other(format!("Anchor not found: #{id}")))
}

impl App {
    pub(super) fn start_hints(&mut self) {
        let hints = self
            .preview
            .as_ref()
            .map_or_else(|| self.page().hints(), Preview::hints);
        if hints.is_empty() {
            self.link_notice("No visible links".into())
        } else {
            self.hints = Some(hints)
        }
    }
    fn link_notice(&mut self, s: String) {
        if let Some(v) = self.preview.as_mut() {
            v.link_notice(s)
        } else {
            self.notice = s
        }
    }
    pub(super) fn hint_key(&mut self, mut hints: Hints, key: KeyEvent) {
        if key.code == Esc {
            return;
        }
        if let Char(c) = key.code
            && !key.modifiers.intersects(Mods::CONTROL | Mods::ALT)
        {
            match hints.input(c) {
                Ok(Some(url)) => {
                    if let Err(e) = self.follow(&url) {
                        self.link_notice(e.to_string())
                    }
                }
                Ok(None) => self.hints = Some(hints),
                Err(e) => self.link_notice(e.into()),
            }
        }
    }
    pub(super) fn poll_browser(&mut self) -> bool {
        let mut failed = false;
        self.browsers.retain_mut(|child| match child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) if status.success() => false,
            _ => {
                failed = true;
                false
            }
        });
        if failed {
            self.link_notice("Could not open link via xdg-open".into())
        }
        failed
    }
    pub(super) fn follow(&mut self, url: &str) -> io::Result<()> {
        let target = navigation::target(url).ok_or_else(|| io::Error::other("Unsupported link"))?;
        let Target::Local { path, fragment } = target else {
            let child = Command::new("xdg-open")
                .arg(url)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            self.browsers.push(child);
            return Ok(());
        };
        if path.is_empty()
            && let Some(v) = &mut self.preview
        {
            return v.fragment(&fragment);
        }
        let mut origin = self.page().checkpoint();
        origin.preview = self.preview.as_ref().map(Preview::position);
        let (id, loc) = if path.is_empty() {
            (self.id(), resolve(self.doc(), &fragment)?)
        } else {
            let local = if let Some(r) = &self.remote {
                r.session.m.resolve(self.doc().dir(), Path::new(&path))
            } else {
                self.doc().dir().join(path)
            };
            if self.fetch(&local, workspace::Destination::Link(self.id(), url.into()))? {
                return Ok(());
            }
            let file = fs::canonicalize(local)?;
            if let Some((&id, doc)) = self.docs.iter().find(|(_, doc)| doc.path == file) {
                (id, resolve(doc, &fragment)?)
            } else {
                let doc = Doc::load(file)?;
                let loc = resolve(&doc, &fragment)?;
                let id = self.next;
                self.next += 1;
                self.docs.insert(id, doc);
                (id, loc)
            }
        };
        if self.id() == id
            && let Some(name) = fragment.strip_prefix("fnref-")
            && self
                .page()
                .jumps
                .back
                .last()
                .is_some_and(|p| p.id == id && p.note.as_deref() == Some(name))
        {
            self.travel(false);
            return Ok(());
        }
        origin.note = fragment.strip_prefix("fn-").map(str::to_owned);
        self.preview = None;
        if self.id() != id {
            self.tab(id);
        }
        self.navigate(loc, Some(origin), true);
        Ok(())
    }

    pub fn go_anchor(&mut self, entry: usize) {
        if entry >= self.doc().anchors.entries().len() {
            self.notice = "Anchor no longer available".into();
            return;
        }
        self.focus = Focus::Page(self.win);
        self.navigate(Location::Entry(entry), Some(self.page().checkpoint()), true)
    }
    pub(super) fn outline_jump(&mut self, entry: usize, commit: bool) {
        if self.outline.origin.is_none() {
            self.outline.origin = Some(self.page().checkpoint());
        }
        let origin = if commit {
            self.outline.origin.take()
        } else {
            None
        };
        self.navigate(Location::Entry(entry), origin, false);
        if commit {
            self.focus = Focus::Page(self.win)
        }
    }
    fn navigate(&mut self, loc: Location, origin: Option<Jump>, context: bool) {
        let doc = &self.docs[&self.id()];
        let page = self.pages.get_mut(&self.win).unwrap();
        if let Some(origin) = origin {
            page.jumps.back.push(origin);
            page.jumps.forward.clear();
        }
        let destination = match loc {
            Location::Entry(i) => page.locate(doc, i, &mut self.library),
            Location::Line(line) => Anchor {
                block: doc.blocks.at_line(line),
                row: 0,
            },
        };
        page.land(destination, doc, &mut self.library, context);
    }

    pub(super) fn travel(&mut self, forward: bool) {
        let mut point = self.page().checkpoint();
        point.preview = self.preview.as_ref().map(Preview::position);
        let history = &mut self.page_mut().jumps;
        let (from, to) = if forward {
            (&mut history.forward, &mut history.back)
        } else {
            (&mut history.back, &mut history.forward)
        };
        if let Some(mut target) = from.pop() {
            point.note = target.note.take();
            to.push(point);
            if target.id != self.id() {
                self.tab(target.id)
            }
            let preview = target.preview;
            self.page_mut().restore(target);
            self.preview = preview.and_then(|position| {
                let mut v = self.page().media(self.doc(), &self.library.renderer)?;
                v.restore_position(position);
                Some(v)
            });
        } else {
            self.notice = if forward {
                "No newer jump"
            } else {
                "No older jump"
            }
            .into()
        }
    }
}
