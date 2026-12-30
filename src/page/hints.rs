use super::*;
use std::sync::Arc;
use unicode_width::UnicodeWidthStr;
#[derive(Default)]
pub struct Hints {
    items: Vec<(u16, u16, Arc<str>)>,
    prefix: usize,
    typed: u32,
}
const KEYS: &[u8] = b"asdfghjklqwertyuiopzxcvbnm";
impl Hints {
    pub fn collect(&mut self, doc: &pt_render::Document, area: Rect, y: isize) {
        let rows = (-y).max(0) as usize..(area.height as isize - y).max(0) as usize;
        let mut seen = std::collections::HashSet::new();
        for link in doc.links(rows) {
            if link.column < area.width as usize && seen.insert(link.id) {
                self.items.push((
                    area.x + link.column as u16,
                    area.y + (y + link.row as isize) as u16,
                    link.target.clone(),
                ));
            }
        }
    }
    pub fn reposition(&mut self, mut current: Self) -> bool {
        if !self
            .items
            .iter()
            .map(|i| &i.2)
            .eq(current.items.iter().map(|i| &i.2))
        {
            return false;
        }
        std::mem::swap(&mut self.items, &mut current.items);
        true
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    fn remaining(&self) -> u32 {
        (self.items.len().saturating_sub(1)).max(1).ilog(KEYS.len()) + 1 - self.typed
    }
    pub fn input(&mut self, c: char) -> Result<Option<Arc<str>>, &'static str> {
        let digit = KEYS
            .iter()
            .position(|&k| c == char::from(k))
            .ok_or("Unknown link hint")?;
        self.prefix = self.prefix * KEYS.len() + digit;
        self.typed += 1;
        let first = self.prefix * KEYS.len().pow(self.remaining());
        let item = self.items.get(first).ok_or("Unknown link hint")?;
        Ok((self.remaining() == 0).then(|| item.2.clone()))
    }
    pub fn draw(&self, buf: &mut Buffer, right: u16) {
        let style = Style::reset()
            .fg(palette::SELECT_BG)
            .bg(palette::MINT)
            .bold();
        let remaining = self.remaining();
        let group = KEYS.len().pow(remaining);
        let start = self.prefix * group;
        for i in start..(start + group).min(self.items.len()) {
            let (x, y, _) = &self.items[i];
            let end = self
                .items
                .get(i + 1)
                .filter(|(_, next, _)| next == y)
                .map_or(right, |n| n.0)
                .min(right);
            if *y >= buf.area.bottom() {
                continue;
            }
            for (col, place) in (*x..end.min(buf.area.right())).zip((0..remaining).rev()) {
                let c = char::from(KEYS[i / KEYS.len().pow(place) % KEYS.len()]);
                if buf[(col, *y)].symbol().width() > 1 && col + 1 < right {
                    buf[(col + 1, *y)].reset()
                }
                let cell = &mut buf[(col, *y)];
                cell.reset();
                cell.set_char(c).set_style(style);
            }
        }
    }
}
