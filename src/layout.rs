use crate::page::Page;
use ratatui::layout::Rect;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Focus {
    Hosts,
    Finder,
    Tree,
    Page(usize),
    Outline,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum Layout {
    Leaf(usize),
    Pair {
        vertical: bool,
        parts: [Box<Layout>; 2],
    },
}
impl Layout {
    pub fn split(&mut self, old: usize, new: usize, vertical: bool) -> bool {
        match self {
            Self::Leaf(i) if *i == old => {
                *self = Self::Pair {
                    vertical,
                    parts: [Box::new(Self::Leaf(new)), Box::new(Self::Leaf(old))],
                };
                true
            }
            Self::Leaf(_) => false,
            Self::Pair { parts, .. } => parts.iter_mut().any(|p| p.split(old, new, vertical)),
        }
    }
    pub fn move_to_edge(&mut self, id: usize, dir: char) {
        if matches!(self, Self::Leaf(_)) {
            return;
        }
        self.remove(id);
        let rest = std::mem::replace(self, Self::Leaf(id));
        let mut parts = [Box::new(Self::Leaf(id)), Box::new(rest)];
        if matches!(dir, 'J' | 'L') {
            parts.swap(0, 1);
        }
        *self = Self::Pair {
            vertical: matches!(dir, 'H' | 'L'),
            parts,
        };
    }
    pub fn remove(&mut self, id: usize) -> bool {
        match self {
            Self::Leaf(i) => *i == id,
            Self::Pair { parts, .. } => {
                for j in 0..2 {
                    if parts[j].remove(id) {
                        *self = std::mem::replace(&mut parts[1 - j], Self::Leaf(0));
                        break;
                    }
                }
                false
            }
        }
    }
    pub fn arrange(
        &self,
        r: Rect,
        pages: &mut BTreeMap<usize, Page>,
        seps: &mut Vec<(Rect, bool)>,
    ) {
        match self {
            Self::Leaf(i) => pages.get_mut(i).unwrap().rect = r,
            Self::Pair { vertical, parts } => {
                let (mut first, mut last, mut sep) = (r, r, r);
                if *vertical {
                    first.width = r.width.saturating_sub(1) / 2;
                    sep.x = first.right();
                    sep.width = r.width.min(1);
                    last.x = sep.right();
                    last.width = r.right() - last.x;
                } else {
                    first.height = r.height.saturating_sub(1) / 2;
                    sep.y = first.bottom();
                    sep.height = r.height.min(1);
                    last.y = sep.bottom();
                    last.height = r.bottom() - last.y;
                }
                parts[0].arrange(first, pages, seps);
                parts[1].arrange(last, pages, seps);
                seps.push((sep, *vertical));
            }
        }
    }
}

pub fn adjacent(
    current: Rect,
    previous: Option<Focus>,
    items: impl Iterator<Item = (Focus, Rect)>,
    dir: char,
) -> Option<Focus> {
    let axes = |r: Rect| match dir {
        'h' | 'l' => (r.x, r.right(), r.y, r.bottom()),
        _ => (r.y, r.bottom(), r.x, r.right()),
    };
    let (a, b, c, d) = axes(current);
    items
        .filter(|(_, r)| !r.is_empty())
        .filter_map(|(focus, r)| {
            let (x, y, u, v) = axes(r);
            let distance = match dir {
                'l' | 'j' if x >= b => x - b,
                'h' | 'k' if y <= a => a - y,
                _ => return None,
            };
            let overlap = d.min(v).saturating_sub(c.max(u));
            if overlap == 0 {
                return None;
            }
            Some((
                (
                    distance,
                    Some(focus) != previous,
                    std::cmp::Reverse(overlap),
                    c.abs_diff(u),
                ),
                focus,
            ))
        })
        .min_by_key(|(s, _)| *s)
        .map(|(_, f)| f)
}
