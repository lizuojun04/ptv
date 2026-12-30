mod nvim;
mod vim;

use crate::doc::Change;
use crossterm::event::KeyEvent;
use nvim::Nvim;
use ratatui::prelude::*;
use std::{io, time::Duration};
use vim::Vim;

pub enum Update {
    Saved(Option<crate::doc::Edit>, bool),
    Notice(String),
    Action(String),
    Yank(String),
    Closed,
    Read,
    Paint,
}

pub enum Editor {
    Neovim(Box<Nvim>),
    Vim(Box<Vim>),
}

impl Editor {
    pub fn new(width: u16, height: u16) -> io::Result<Self> {
        match Nvim::new(width, height) {
            Ok(editor) => Ok(Self::Neovim(Box::new(editor))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vim::new(width, height)
                .map(|v| Self::Vim(Box::new(v)))
                .map_err(|e| {
                    if e.kind() == io::ErrorKind::NotFound {
                        io::Error::new(e.kind(), "Block editing requires nvim or vim")
                    } else {
                        e
                    }
                }),
            Err(e) => Err(e),
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Neovim(_) => "NVIM",
            Self::Vim(_) => "VIM",
        }
    }
    pub fn mode(&self) -> &str {
        match self {
            Self::Neovim(v) => &v.mode,
            Self::Vim(v) => &v.mode,
        }
    }
    pub fn mode_changed(&self) -> bool {
        match self {
            Self::Neovim(v) => v.mode_changed,
            Self::Vim(v) => v.mode_changed,
        }
    }
    pub fn cursor(&self, area: Rect) -> Option<Position> {
        let (x, y) = match self {
            Self::Neovim(v) => v.cursor(),
            Self::Vim(v) => v.cursor(),
        }?;
        (x < area.width && y < area.height).then(|| Position::new(area.x + x, area.y + y))
    }
    pub fn change(&self) -> Option<&Change> {
        match self {
            Self::Neovim(v) => v.change.as_ref(),
            Self::Vim(v) => v.change.as_ref(),
        }
    }
    pub fn load(&mut self, c: Change, preload: bool) -> io::Result<()> {
        match self {
            Self::Neovim(v) if preload => v.prepare(c),
            Self::Neovim(v) => v.edit(c),
            Self::Vim(v) => v.load(c, preload),
        }
    }
    pub fn wait(&self, d: Duration) -> io::Result<()> {
        match self {
            Self::Neovim(v) => v.wait(d),
            Self::Vim(v) => v.wait(d),
        }
    }
    pub fn key(&mut self, k: KeyEvent) -> io::Result<()> {
        match self {
            Self::Neovim(v) => v.key(k),
            Self::Vim(v) => v.key(k),
        }
    }
    pub fn paste(&mut self, s: &str) -> io::Result<()> {
        match self {
            Self::Neovim(v) => v.paste(s),
            Self::Vim(v) => v.paste(s),
        }
    }
    pub fn poll(&mut self) -> Vec<Update> {
        match self {
            Self::Neovim(v) => v.poll(),
            Self::Vim(v) => v.poll(),
        }
    }
    pub fn resize(&mut self, w: u16, h: u16) -> io::Result<()> {
        match self {
            Self::Neovim(v) => v.resize(w, h),
            Self::Vim(v) => v.resize(w, h),
        }
    }
    pub fn draw(&mut self, f: &mut Frame, r: Rect, full: bool) -> Rect {
        match self {
            Self::Neovim(v) => v.draw(f, r, full),
            Self::Vim(v) => v.draw(f, r),
        }
    }
}
