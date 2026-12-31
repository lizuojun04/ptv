mod embeds;
mod files;
mod insert;
mod links;
mod page_find;
mod scroll;
mod shortcuts;
mod tree_find;
use super::*;
use crossterm::event::KeyCode;
use ratatui::{Terminal, backend::TestBackend, style::Color};
use std::thread::sleep;

fn setup(text: &str) -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.md");
    fs::write(&p, text).unwrap();
    let mut app = App::new(
        dir.path().into(),
        vec![p],
        Mode::Blocks,
        pt_render::Plugins::theme("tide"),
    )
    .unwrap();
    screen(&mut app);
    (dir, app)
}
fn draw(app: &mut App, w: u16, h: u16) -> ratatui::buffer::Buffer {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| app.draw(f, &mut vec![])).unwrap();
    term.backend().buffer().clone()
}
fn screen(app: &mut App) -> String {
    let b = draw(app, 118, 24);
    b.content
        .chunks(118)
        .map(|line| line.iter().map(|c| c.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}
fn key(a: &mut App, k: KeyCode, m: Mods) {
    a.key(KeyEvent::new(k, m)).unwrap();
    screen(a);
}
fn keys(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, Char(c), Mods::NONE)
    }
}
fn wait(a: &mut App, test: impl Fn(&App, &str) -> bool) {
    let now = Instant::now();
    loop {
        a.tick();
        let text = screen(a);
        if test(a, &text) {
            break;
        }
        assert!(now.elapsed() < Duration::from_secs(5), "timed out: {text}");
        sleep(Duration::from_millis(14))
    }
}

#[test]
fn quoted_chinese_list_items_keep_bold_across_reflow() {
    use ratatui::style::Modifier;
    let input = "* **一句话理解**：**“实习生快速打草稿，大教授一次性批改”——无损推理。**\n\
                 * **一句话理解**：**“教练坐副驾”**——机器人模仿学习。";
    let (_dir, mut app) = setup(input);
    for width in [118, 34, 80] {
        let buf = draw(&mut app, width, 20);
        let cells = &buf.content[width as usize..19 * width as usize];
        assert!(!cells.iter().any(|c| c.symbol() == "*"));
        let bold: String = cells
            .iter()
            .filter(|c| c.modifier.contains(Modifier::BOLD) && c.symbol() != " ")
            .map(|c| c.symbol())
            .collect();
        assert_eq!(
            bold,
            "一句话理解“实习生快速打草稿，大教授一次性批改”——无损推理。一句话理解“教练坐副驾”"
        );
    }
    assert_eq!(&*app.doc().text, input);
}

#[test]
fn scroll_selection_tabs_focus_and_window_picker() {
    let (t, mut a) = setup(
        &(1..120)
            .map(|i| format!("# H{i}\n\nbody{i}\n\n"))
            .collect::<String>(),
    );
    keys(&mut a, "j");
    assert_eq!(a.page().reader.top.row, 1);
    keys(&mut a, "k");
    assert_eq!(a.page().reader.top.row, 0);
    keys(&mut a, "d");
    assert_eq!(a.page().reader.top.block, 5);
    keys(&mut a, "u");
    assert_eq!(a.page().reader.top.block, 0);
    keys(&mut a, "f");
    assert_eq!(a.page().reader.top.block, 11);
    keys(&mut a, "b");
    assert_eq!(a.page().reader.top.block, 0);
    keys(&mut a, "iggj");
    assert_eq!(a.page().reader.cursor(), Some(1));
    keys(&mut a, "k");
    assert_eq!(a.page().reader.cursor(), Some(0));
    keys(&mut a, "jk");
    assert_eq!(a.page().reader.cursor(), Some(0));
    keys(&mut a, "q");
    assert_eq!(a.page().reader.cursor(), None);
    keys(&mut a, " oj");
    key(&mut a, Enter, Mods::NONE);
    assert_eq!(a.page().reader.current(), 2);
    key(&mut a, Char('l'), Mods::ALT);
    assert_eq!(a.focus, Focus::Outline);
    key(&mut a, Char('h'), Mods::ALT);
    assert_eq!(a.focus, Focus::Page(1));
    key(&mut a, Char('w'), Mods::CONTROL);
    keys(&mut a, "v");
    assert_eq!(a.win, 2);
    key(&mut a, Char('l'), Mods::ALT);
    assert_eq!(a.win, 1);
    key(&mut a, Char('w'), Mods::CONTROL);
    keys(&mut a, "s");
    assert_eq!(a.win, 3);
    key(&mut a, Char('j'), Mods::ALT);
    assert_eq!(a.win, 1);
    key(&mut a, Char('k'), Mods::ALT);
    assert_eq!(a.win, 3);
    fs::write(t.path().join("b.md"), "Other").unwrap();
    keys(&mut a, " ejo");
    assert!(a.picker.is_some());
    keys(&mut a, "b");
    assert_eq!(a.win, 2);
    assert_eq!(&*a.doc().text, "Other");
    keys(&mut a, " k");
    assert_eq!(a.id(), 1);
    keys(&mut a, " j");
    assert_eq!(a.id(), 2);
    for w in [170, 100, 54, 31, 16, 12, 130] {
        draw(&mut a, w, 15);
    }
}
#[test]
fn explorer_operations_are_real_and_cannot_overwrite() {
    let (t, mut a) = setup("file");
    let p = t.path();
    fs::create_dir(p.join("folder")).unwrap();
    keys(&mut a, " er");
    key(&mut a, Char('u'), Mods::CONTROL);
    keys(&mut a, "b.md");
    key(&mut a, Enter, Mods::NONE);
    assert_eq!(a.doc().path, p.join("b.md"));
    keys(&mut a, "ykp");
    assert_eq!(fs::read_to_string(p.join("folder/b.md")).unwrap(), "file");
    assert!(tree::transfer(&p.join("b.md"), &p.join("folder/b.md"), true).is_err());
    assert!(tree::transfer(&p.join("folder"), &p.join("folder/loop"), false).is_err());
    keys(&mut a, "la");
    keys(&mut a, "new.md");
    key(&mut a, Enter, Mods::NONE);
    assert!(p.join("folder/new.md").exists());
    keys(&mut a, "xhhjp");
    assert!(p.join("new.md").exists());
    assert!(!p.join("folder/new.md").exists());
    keys(&mut a, "dn");
    assert!(p.join("new.md").exists());
    keys(&mut a, "dy");
    assert!(!p.join("new.md").exists());
}
#[test]
fn external_changes_reflow_every_split_outline_and_inactive_tab() {
    let (t, mut a) = setup("# Title\n\nSecond\n\n## Last");
    let path = a.doc().path.clone();
    keys(&mut a, "jj o");
    key(&mut a, Char('h'), Mods::ALT);
    key(&mut a, Char('w'), Mods::CONTROL);
    keys(&mut a, "v");
    fs::write(&path, "# Title\n\nSecond\n\n## Fresh").unwrap();
    wait(&mut a, |_, s| s.matches("Fresh").count() >= 3);
    let tmp = t.path().join("tmp");
    fs::write(&tmp, "# Inserted\n\n# Title\n\nSecond\n\n## Renamed").unwrap();
    fs::rename(tmp, &path).unwrap();
    wait(&mut a, |a, s| {
        a.pages.values().all(|p| p.reader.top.block == 2) && s.matches("Renamed").count() >= 3
    });
    let other = t.path().join("other.md");
    fs::write(&other, "other").unwrap();
    a.open(&other, 0).unwrap();
    screen(&mut a);
    fs::remove_file(&path).unwrap();
    wait(&mut a, |_, s| s.contains("keeping last view"));
    fs::write(&path, "# Back").unwrap();
    wait(&mut a, |_, s| s.contains("Back"));
    keys(&mut a, " k");
    assert!(screen(&mut a).contains("Back"));
}
#[test]
fn media_arriving_after_document_and_being_overwritten_refreshes_without_input() {
    let (t, mut a) = setup("![](new%20image.png)");
    let p = t.path().join("new image.png");
    wait(&mut a, |_, s| s.contains("Image not found"));
    image::RgbImage::new(12, 10).save(&p).unwrap();
    wait(&mut a, |_, s| s.contains("m preview") && s.contains("▀"));
    keys(&mut a, "m");
    fs::write(&p, "invalid").unwrap();
    wait(&mut a, |_, s| s.contains("decode failed"));
    keys(&mut a, "q");
    image::RgbImage::new(20, 10).save(&p).unwrap();
    wait(&mut a, |_, s| s.contains("m preview"));
    a.open(&p, 0).unwrap();
    wait(&mut a, |_, s| s.contains("m preview"));
}
#[test]
fn colors_and_wrapped_blocks_follow_tide() {
    let (_t, mut a) = setup(
        "### Title\n\n**Strong**\n\n`Inline`\n\n| a | b |\n|---|---|\n|中文|2|\n\n- a\n- b\n\n> quote",
    );
    let b = draw(&mut a, 60, 26);
    for (token, fg) in [
        ("T", 0xe08ba0),
        ("S", 0x74d6c1),
        ("I", 0x22b0bf),
        ("│", 0x415f73),
    ] {
        assert!(
            b.content
                .iter()
                .any(|c| c.symbol() == token && c.fg == Color::from_u32(fg)),
            "{token}"
        );
    }
    for w in 12..90 {
        draw(&mut a, w, 24);
    }
}

#[test]
fn editor_keeps_markdown_source_visible_and_colors_reused_blocks() {
    let (_dir, mut app) = setup(
        "### Title\n\n**采样** 和 `lux`\n\n- [x] done\n- [ ] next\n\n```python\nprint(123)\n```",
    );
    keys(&mut app, "igg");
    for (source, colors) in [
        ("### Title", [("#", 0x6c8ba2), ("T", 0xe08ba0)]),
        ("**采", [("采", 0x74d6c1), ("l", 0x22b0bf)]),
        ("- [x] done", [("x", 0x84deaf), ("[", 0x89a1b6)]),
        ("print(123)", [("p", 0x74d6c1), ("1", 0xf2bd84)]),
    ] {
        keys(&mut app, "i");
        wait(&mut app, |a, s| {
            a.editor_cursor().is_some() && s.contains(source)
        });
        let buf = draw(&mut app, 118, 24);
        let grid = app.page().edit_rect;
        for (symbol, rgb) in colors {
            assert!(
                (grid.top()..grid.bottom()).any(|y| {
                    (grid.left()..grid.right()).any(|x| {
                        let cell = &buf[(x, y)];
                        cell.symbol() == symbol && cell.fg == Color::from_u32(rgb)
                    })
                }),
                "{symbol} in {source}"
            );
        }
        keys(&mut app, "q");
        wait(&mut app, |a, _| !a.editing());
        keys(&mut app, "j");
    }
}

#[test]
fn live_block_and_conflict_keep_the_agent_and_the_user_text() {
    let (dir, mut a) = setup("# Header\n\nOriginal\n\nTail");
    let path = a.doc().path.clone();
    keys(&mut a, "iii");
    wait(&mut a, |_, s| s.contains("VIM INSERT"));
    keys(&mut a, "Mine");
    wait(&mut a, |_, s| s.contains("MineOriginal"));
    fs::write(&path, "# External\n\nAgent\n\nTail").unwrap();
    wait(&mut a, |_, s| {
        s.contains("External change in this block") && s.contains("MineOriginal")
    });
    key(&mut a, Esc, Mods::NONE);
    wait(&mut a, |a, _| a.editor.as_ref().unwrap().mode() == "normal");
    key(&mut a, Esc, Mods::NONE);
    wait(&mut a, |a, s| a.editing() && s.contains("overlaps"));
    let copy = dir.path().join("copy.md");
    keys(&mut a, &format!(":w {}", copy.display()));
    key(&mut a, Enter, Mods::NONE);
    wait(&mut a, |_, _| {
        fs::read_to_string(&copy).is_ok_and(|s| s.contains("MineOriginal"))
    });
    assert!(fs::read_to_string(&copy).unwrap().contains("MineOriginal"));
    keys(&mut a, ":q!");
    key(&mut a, Enter, Mods::NONE);
    wait(&mut a, |a, s| !a.editing() && s.contains("Agent"));
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "# External\n\nAgent\n\nTail"
    );
}
#[test]
fn external_editor_shortcut_works_on_source_and_in_block_mode() {
    let (t, mut a) = setup("# Header\n\nParagraph");
    let path = t.path().join("f.py");
    fs::write(&path, "print('abc')").unwrap();
    a.open(&path, 0).unwrap();
    key(&mut a, Char('e'), Mods::CONTROL);
    assert!(matches!(a.action.take(), Some(Action::Editor)));
    keys(&mut a, " kiii");
    wait(&mut a, |_, s| s.contains("VIM INSERT"));
    key(&mut a, Char('e'), Mods::CONTROL);
    wait(&mut a, |a, _| {
        matches!(a.action, Some(Action::Editor)) && !a.editing()
    });
}

#[test]
fn narrow_mixed_media_math_table_and_nested_list() {
    let (_t, mut a) = setup(
        "### 题目\n\n- alpha\n  - 小标题\n\n|图|推导|说明|\n|---|---|---|\n|![](cat.png)|$$x=2$$|当 $x=2$ 得 $x^2=4$|\n\n> **重点**\n\n```python\nprint(3)\n```\n\n$$x+2$$\n\n$$x^2$$",
    );
    for width in [13, 32, 54, 98, 190, 48, 13] {
        a.tick();
        draw(&mut a, width, 60);
    }
    keys(&mut a, " e o");
    for width in 12..90 {
        draw(&mut a, width, 40);
    }
}

#[test]
fn moving_a_split_keeps_its_buffer_and_its_scroll_anchor() {
    let (_t, mut a) = setup("# One\n\n# Two");
    for c in ['v', 's'] {
        key(&mut a, Char('w'), Mods::CONTROL);
        key(&mut a, Char(c), Mods::NONE);
    }
    keys(&mut a, "jj");
    let anchor = a.page().reader.top.block;
    let win = a.win;
    for dir in ['H', 'L', 'K', 'J'] {
        key(&mut a, Char('w'), Mods::CONTROL);
        key(&mut a, Char(dir), Mods::SHIFT);
        assert_eq!(
            (a.win, a.page().reader.top.block, a.pages.len()),
            (win, anchor, 3)
        );
        let r = a.page().rect;
        match dir {
            'H' => assert_eq!(r.x, 0),
            'L' => assert_eq!(r.right(), 118),
            'K' => assert_eq!(r.y, 1),
            'J' => assert_eq!(r.bottom(), 22),
            _ => unreachable!(),
        }
    }
}

#[test]
fn gallery_tracks_assets_even_while_a_different_item_is_open() {
    let (t, mut a) = setup(
        "![one](a.png)\n\n![two](b.png)\n\n$$x=2$$\n\n~~~mermaid\nflowchart LR\nA --> B\n~~~",
    );
    for name in ["a.png", "b.png"] {
        image::RgbImage::new(6, 4)
            .save(t.path().join(name))
            .unwrap()
    }
    wait(&mut a, |_, s| s.matches(" image").count() == 2);
    keys(&mut a, "m");
    assert!(screen(&mut a).contains("Image · 1/4"));
    fs::write(t.path().join("b.png"), "replacing file").unwrap();
    sleep(Duration::from_millis(100));
    a.tick();
    keys(&mut a, "n");
    wait(&mut a, |_, s| s.contains("decode failed"));
    keys(&mut a, "ns");
    let display = screen(&mut a);
    assert!(
        display.contains("x=2") && display.contains("Formula · 3/4"),
        "{display}"
    );
    keys(&mut a, "ns");
    let display = screen(&mut a);
    assert!(
        display.contains("A --> B") && display.contains("Mermaid · 4/4"),
        "{display}"
    );
    keys(&mut a, "n");
    assert!(screen(&mut a).contains("Image · 1/4"));
    keys(&mut a, "p");
    assert!(screen(&mut a).contains("Mermaid · 4/4"));
    keys(&mut a, "m");
    wait(&mut a, |_, s| s.contains("decode failed"));
}

#[test]
fn rapid_normal_insert_and_two_stage_exit() {
    for chord in [false, true] {
        let (_dir, mut a) = setup("# Head\n\nother");
        keys(&mut a, "iii");
        wait(&mut a, |_, s| s.contains("VIM INSERT"));
        let exit = if chord {
            vec![Char('j'), Char('k'), Char('q'), Char('q')]
        } else {
            vec![Esc; 3]
        };
        for k in exit {
            a.key(KeyEvent::new(k, Mods::NONE)).unwrap();
        }
        wait(&mut a, |a, _| {
            !a.editing() && a.page().reader.cursor().is_none()
        });
        assert_eq!(&*a.doc().text, "# Head\n\nother");
        keys(&mut a, "ijii");
        wait(&mut a, |_, s| {
            s.contains("VIM INSERT") && s.contains("other")
        });
        keys(&mut a, "freshjk");
        wait(&mut a, |_, s| s.contains("VIM NORMAL"));
        key(&mut a, Esc, Mods::NONE);
        wait(&mut a, |a, _| !a.editing());
        assert_eq!(&*a.doc().text, "# Head\n\nfreshother");
    }
}

#[test]
fn jk_only_leaves_insert_and_preserves_pastes_and_literal_text() {
    let (_dir, mut a) = setup("First\nSecond\n\nbody");
    keys(&mut a, "ijk");
    assert_eq!(a.page().reader.cursor(), Some(0));
    keys(&mut a, "i");
    wait(&mut a, |_, s| {
        s.contains("VIM NORMAL") && s.contains("Second")
    });
    keys(&mut a, "jk");
    keys(&mut a, "iqj");
    wait(&mut a, |_, s| {
        s.contains("qjFirst") && s.contains("VIM INSERT")
    });
    sleep(Duration::from_millis(300));
    keys(&mut a, "kj");
    wait(&mut a, |_, s| s.contains("qjkjFirst"));
    a.paste("jk文".into()).unwrap();
    wait(&mut a, |_, s| s.contains("qjkjjk文"));
    keys(&mut a, "kjk");
    wait(&mut a, |_, s| {
        s.contains("VIM NORMAL") && s.contains("qjkjjk文 kFirst")
    });
    keys(&mut a, "q");
    wait(&mut a, |a, _| !a.editing());
    assert_eq!(&*a.doc().text, "qjkjjk文kFirst\nSecond\n\nbody");
    assert_eq!(a.page().reader.cursor(), Some(0));
    key(&mut a, Esc, Mods::NONE);
    assert_eq!(a.page().reader.cursor(), None);
}

#[test]
fn prepared_source_is_invalidated_on_external_edit_before_open() {
    let (_dir, mut a) = setup("# old\n\nbefore");
    keys(&mut a, "ij");
    wait(&mut a, |a, _| {
        a.editor.as_ref().is_some_and(|e| e.mode() == "normal")
    });
    fs::write(&a.doc().path, "# old\n\nafter").unwrap();
    a.refresh();
    keys(&mut a, "iiXjk");
    wait(&mut a, |_, s| {
        s.contains("VIM NORMAL") && s.contains("Xafter")
    });
    keys(&mut a, "q");
    wait(&mut a, |a, _| !a.editing());
    assert_eq!(&*a.doc().text, "# old\n\nXafter");
}

#[test]
fn padded_preview_in_each_split_and_immediate_jk_move() {
    let (_t, mut a) = setup(&format!("{}\n\n{}", "x".repeat(196), "body\n\n".repeat(50)));
    key(&mut a, Char('w'), Mods::CONTROL);
    keys(&mut a, "v");
    let b = draw(&mut a, 118, 24);
    for p in a.pages.values() {
        let r = p.rect;
        for x in r.x..r.right() {
            let pad = x < r.x + 2 || x >= r.right() - 2;
            assert_eq!(b[(x, r.y)].symbol(), if pad { " " } else { "x" });
        }
    }
    let positions = a.page().visible.clone();
    keys(&mut a, "i");
    assert_eq!(positions, a.page().visible);
    let b = draw(&mut a, 118, 24);
    for (&win, p) in &a.pages {
        let r = p.rect;
        let row: String = (r.x..r.right()).map(|x| b[(x, r.y)].symbol()).collect();
        let body = "x".repeat(usize::from(r.width) - 4);
        assert_eq!(row, format!("  {body}  "));
        let middle = r.y + r.height / 2;
        let marked = (middle - 1..=middle).any(|y| b[(r.x, y)].symbol() == "");
        assert_eq!(marked, win == a.win);
    }
    let last = a.page().visible.last().unwrap().0;
    a.select((last - a.page().reader.current()) as isize);
    let anchor = a.page().reader.top;
    let block = a.page().reader.current();
    keys(&mut a, "j");
    assert_eq!(a.page().reader.current(), block + 1);
    assert!(a.page().reader.top.block > anchor.block);
    keys(&mut a, "k");
    assert_eq!(a.page().reader.cursor(), Some(block));
    assert_eq!(a.page().reader.current(), block);
}

#[test]
fn outline_guides_folding_navigation_and_tree_disclosure() {
    let (t, mut a) = setup("# root\n\n## one\n\n#### nested\n\n## two\n");
    fs::create_dir(t.path().join("folder")).unwrap();
    keys(&mut a, " e");
    let b = draw(&mut a, 118, 24);
    let arrow = b.content.iter().find(|c| c.symbol() == "⏵").unwrap();
    assert_eq!(arrow.fg, Color::from_u32(0x607d92));
    assert!(!screen(&mut a).contains(['├', '└']));
    keys(&mut a, " e o");
    let s = screen(&mut a);
    assert!(
        s.contains(" 󰬶 root")
            && s.contains("   󰬶 one")
            && s.contains("  │ └ 󰬶 nested")
            && s.contains("  └ 󰬶 two"),
        "{s}"
    );
    keys(&mut a, "lh");
    assert!(screen(&mut a).contains("   󰬶 one"));
    keys(&mut a, "j");
    assert_eq!(a.outline.idx, 2);
    keys(&mut a, "kll");
    assert_eq!(a.outline.idx, 2);
    keys(&mut a, "h");
    assert_eq!(a.outline.idx, 1);
    keys(&mut a, "jo");
    assert_eq!(a.focus, Focus::Page(1));
    assert_eq!(a.page().reader.current(), 2);
    key(&mut a, Char('l'), Mods::ALT);
    assert_eq!(a.focus, Focus::Outline);
    assert_eq!(a.outline.idx, 2);
}

#[test]
fn outline_keeps_the_reading_heading_separate_from_the_keyboard_cursor() {
    use crate::palette::{SELECT_BG, TABLE_RULE};
    let (_dir, mut a) = setup("# Root\n## First\n### Left\n### Right\n## Last");
    keys(&mut a, " o2j");
    let b = draw(&mut a, 118, 24);
    let Rect { x, y, .. } = a.right;
    assert_eq!(b[(x + 4, y)].fg, Color::from_u32(0x84deaf));
    assert_eq!(b[(x + 4, y)].bg, SELECT_BG);
    assert_eq!(b[(x + 8, y)].bg, Color::Reset);
    assert_eq!(b[(x, y + 2)].bg, TABLE_RULE);
    assert_eq!(b[(x + 2, y + 2)].symbol(), "│");
    assert_eq!(b[(x + 4, y + 2)].symbol(), "├");
    assert_eq!(b[(x + 4, y + 3)].symbol(), "└");
    assert_eq!(b[(x + 6, y + 2)].fg, Color::from_u32(0xe08ba0));
    assert_eq!(b[(x + 8, y + 2)].fg, Color::from_u32(0xb8ccdc));
    assert_eq!(b[(a.right.right() - 1, y + 2)].bg, SELECT_BG);
    key(&mut a, Tab, Mods::NONE);
    keys(&mut a, "j");
    let b = draw(&mut a, 118, 24);
    assert_eq!(b[(x + 4, y)].bg, Color::Reset);
    assert_eq!(b[(x + 8, y + 2)].fg, Color::from_u32(0x84deaf));
    assert_eq!(b[(x, y + 3)].bg, TABLE_RULE);
    keys(&mut a, "hhj");
    let b = draw(&mut a, 118, 24);
    assert_eq!(b[(x + 2, y + 1)].symbol(), "");
    assert_eq!(b[(x + 4, y + 1)].symbol(), "󰬶");
    assert_eq!(b[(x + 6, y + 1)].fg, Color::from_u32(0x84deaf));
    assert_eq!(b[(x + 6, y + 2)].symbol(), "L");
}

#[test]
fn outline_leaves_room_for_deep_titles_in_narrow_windows() {
    let (_dir, mut a) = setup("# a\n## b\n### c\n#### d\n##### e\n###### 末尾\n# next");
    keys(&mut a, " o5j");
    for width in [12, 18, 26, 36, 48, 118] {
        let b = draw(&mut a, width, 14);
        let r = a.right;
        let line: String = (r.x..r.right()).map(|x| b[(x, r.y + 5)].symbol()).collect();
        assert!(line.contains('末'), "{width} {line:?}");
        if width == 118 {
            assert!(line.starts_with("          └ 󰬶 末"), "{line:?}");
            assert_eq!(b[(r.x, r.y + 6)].symbol(), " ");
            assert_eq!(b[(r.x + 2, r.y + 6)].symbol(), "󰬶");
        }
    }
}

#[test]
fn closing_split_reindexes_outline_of_remaining_doc() {
    let (t, mut a) = setup("# only\n");
    keys(&mut a, " o");
    key(&mut a, Char('h'), Mods::ALT);
    key(&mut a, Char('w'), Mods::CONTROL);
    keys(&mut a, "v");
    let p = t.path().join("many.md");
    fs::write(&p, "# different\n\n## index\n").unwrap();
    a.open(&p, 0).unwrap();
    assert!(screen(&mut a).contains("└ 󰬶 index"));
    keys(&mut a, "q");
    assert!(screen(&mut a).contains("󰬶 only"));
}

#[test]
fn editor_cursor_tracks_split_offset_and_disappears_without_a_grid() {
    let (_dir, mut a) = setup("中文");
    key(&mut a, Char('w'), Mods::CONTROL);
    keys(&mut a, "v");
    key(&mut a, Char('l'), Mods::ALT);
    keys(&mut a, "i");
    assert!(a.editor_cursor().is_none());
    keys(&mut a, "i");
    wait(&mut a, |a, _| a.editor_cursor().is_some());
    keys(&mut a, "l");
    wait(&mut a, |a, _| {
        a.editor_cursor()
            .is_some_and(|(p, _)| p.x == a.page().rect.x + 4)
    });
    for width in [118, 10, 76] {
        let buf = draw(&mut a, width, 24);
        if width == 10 {
            assert!(a.editor_cursor().is_none());
        } else {
            let (pos, _) = a.editor_cursor().unwrap();
            assert!(pos.x > width / 2);
            assert_eq!(buf[pos].symbol(), "文");
        }
    }
}

#[test]
fn incremental_edit_preserves_preview_and_matches_full_redraw() {
    let (_t, mut a) = setup("## Title\n\nFirst\nSecond\n\nTail");
    let mut term = Terminal::new(TestBackend::new(118, 24)).unwrap();
    let mut display = crate::display::Display::default();
    keys(&mut a, "ii");
    wait(&mut a, |_, s| s.contains("VIM NORMAL"));
    display.draw(&mut term, &mut a, &mut vec![]).unwrap();
    for (input, expected) in [
        ("ji", "VIM INSERT"),
        ("Hello", "HelloSecond"),
        ("jk", "VIM NORMAL"),
        ("V", "VIM VISUAL"),
    ] {
        for c in input.chars() {
            a.key(KeyEvent::new(Char(c), Mods::NONE)).unwrap();
        }
        let start = Instant::now();
        loop {
            if a.tick() {
                display.draw(&mut term, &mut a, &mut vec![]).unwrap();
            }
            if std::mem::take(&mut a.grid_dirty) {
                display.update_editor(&mut term, &mut a).unwrap();
            }
            let s: String = term
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect();
            if s.contains(expected) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(3), "{expected} {s}");
            sleep(Duration::from_millis(2));
        }
        assert_eq!(term.backend().buffer(), &draw(&mut a, 118, 24));
    }
    key(&mut a, Esc, Mods::NONE);
    keys(&mut a, "q");
    wait(&mut a, |a, _| !a.editing());
    display.draw(&mut term, &mut a, &mut vec![]).unwrap();
    assert_eq!(term.backend().buffer(), &draw(&mut a, 118, 24));
    assert!(a.doc().text.contains("HelloSecond"));
}

#[test]
fn write_keeps_entire_new_source_in_the_editor_until_exit() {
    let (_dir, mut app) = setup("");
    keys(&mut app, "iii");
    wait(&mut app, |_, s| s.contains("VIM INSERT"));
    let text = "# DocTitle\n\nParagraphText\n\n- FirstItem\n- SecondItem\n\n## EndTitle";
    app.paste(text.to_owned()).unwrap();
    wait(&mut app, |_, s| s.contains("EndTitle"));
    key(&mut app, Esc, Mods::NONE);
    keys(&mut app, ":w");
    key(&mut app, Enter, Mods::NONE);
    wait(&mut app, |a, s| {
        a.doc().blocks.len() == 4 && s.contains("VIM NORMAL") && s.contains("DocTitle")
    });
    for name in [
        "DocTitle",
        "ParagraphText",
        "FirstItem",
        "SecondItem",
        "EndTitle",
    ] {
        assert_eq!(screen(&mut app).matches(name).count(), 1, "{name}");
    }
    keys(&mut app, "Go");
    app.paste("\nOneMore".to_owned()).unwrap();
    key(&mut app, Esc, Mods::NONE);
    keys(&mut app, ":w");
    key(&mut app, Enter, Mods::NONE);
    wait(&mut app, |a, s| {
        a.doc().blocks.len() == 5 && s.contains("OneMore")
    });
    assert_eq!(screen(&mut app).matches("OneMore").count(), 1);
    keys(&mut app, "q");
    wait(&mut app, |a, s| !a.editing() && s.contains("OneMore"));
    assert_eq!(app.doc().blocks.len(), 5);
    keys(&mut app, "j");
    assert_eq!(app.page().reader.current(), 1);
    keys(&mut app, "u");
    assert_eq!(&*app.doc().text, text);
    keys(&mut app, "u");
    assert_eq!(&*app.doc().text, "");
    keys(&mut app, "rr");
    assert_eq!(app.doc().blocks.len(), 5);
}

#[test]
fn saving_in_middle_preserves_neighbors_and_other_split() {
    let (_dir, mut app) = setup("AboveIt\n\nOldPart\n\nBelowIt");
    key(&mut app, Char('w'), Mods::CONTROL);
    keys(&mut app, "vii");
    wait(&mut app, |_, s| s.contains("VIM NORMAL"));
    keys(&mut app, "cc");
    wait(&mut app, |_, s| s.contains("VIM INSERT"));
    app.paste("FirstPart\n\nSecondPart".into()).unwrap();
    key(&mut app, Esc, Mods::NONE);
    keys(&mut app, ":w");
    key(&mut app, Enter, Mods::NONE);
    wait(&mut app, |a, s| {
        a.doc().blocks.len() == 4 && s.matches("FirstPart").count() == 2
    });
    let s = screen(&mut app);
    for name in ["AboveIt", "FirstPart", "SecondPart", "BelowIt"] {
        assert_eq!(s.matches(name).count(), 2, "{name} {s}");
    }
    let path = app.doc().path.clone();
    fs::write(
        path,
        "TopAdded\n\nAboveIt\n\nFirstPart\n\nSecondPart\n\nBelowIt",
    )
    .unwrap();
    wait(&mut app, |a, s| {
        a.doc().blocks.len() == 5 && s.matches("SecondPart").count() == 2
    });
    keys(&mut app, "ggdG:w");
    key(&mut app, Enter, Mods::NONE);
    wait(&mut app, |a, _| a.doc().blocks.len() == 3);
    let s = screen(&mut app);
    assert_eq!(s.matches("AboveIt").count(), 2, "{s}");
    assert_eq!(s.matches("BelowIt").count(), 2, "{s}");
}

#[test]
fn space_w_closes_only_the_active_tab_and_last_tab_returns_home() {
    let (dir, mut a) = setup("FirstDoc");
    let other = dir.path().join("two.md");
    fs::write(&other, "SecondDoc").unwrap();
    a.open(&other, 0).unwrap();
    screen(&mut a);
    key(&mut a, Char('w'), Mods::CONTROL);
    a.since -= Duration::from_secs(2);
    a.tick();
    assert_eq!(a.docs.len(), 2);
    for split in ["v", "s"] {
        key(&mut a, Char('w'), Mods::CONTROL);
        keys(&mut a, split);
        assert_eq!((a.docs.len(), a.pages.len()), (2, 2));
        key(&mut a, Char('w'), Mods::CONTROL);
        keys(&mut a, "q");
        assert_eq!((a.docs.len(), a.pages.len()), (2, 1));
    }
    keys(&mut a, " k");
    assert!(a.doc().text.contains("FirstDoc"));
    keys(&mut a, " w");
    assert_eq!(a.docs.len(), 1);
    assert_eq!(a.doc().path, other);
    keys(&mut a, " w");
    assert_eq!((a.id(), a.pages.len()), (0, 1));
    assert!(!a.exit);
    assert!(screen(&mut a).contains("Open a file"));
    a.open(&other, 0).unwrap();
    assert!(screen(&mut a).contains("SecondDoc"));
    assert!(!a.docs.contains_key(&0));
}

#[test]
fn shared_plugins_reach_page_colors_icons_source_copy_and_gallery() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("samples.md");
    fs::write(
        &path,
        "### Demo\n\n~~~sample\nabc\n~~~\n\n~~~results\nA|42\n~~~",
    )
    .unwrap();
    let config = serde_json::json!([{
        "id":"lab","theme":{"base":"tide","colors":{"h3":"#aabbcc"}},
        "icons":{"code":{"sample":{"glyph":"!","color":"#00e5ff"}}},
        "markdown":{
            "renderers":{"tab":{"target":"table","split":"|","line":"$1\t$2","header":"Name\tValue"}},
            "fences":{"results":"render:tab"}
        }
    }]);
    let mut app = App::new(
        root.path().into(),
        vec![path],
        Mode::Blocks,
        pt_render::Plugins::new(&config, "lab"),
    )
    .unwrap();
    let buffer = draw(&mut app, 78, 21);
    for (glyph, rgb) in [("D", 0xaabbcc), ("!", 0x00e5ff)] {
        assert!(
            buffer
                .content
                .iter()
                .any(|cell| cell.symbol() == glyph && cell.fg == Color::from_u32(rgb))
        );
    }
    assert_eq!(app.page().snippet().as_deref(), Some("abc\n"));
    keys(&mut app, "m");
    assert!(screen(&mut app).contains("sample · 1/2"));
    keys(&mut app, "n");
    let table = screen(&mut app);
    assert!(
        table.contains("Table · 2/2") && table.contains("Name") && table.contains("42"),
        "{table}"
    );
    keys(&mut app, "s");
    assert!(screen(&mut app).contains("A|42"));
}

#[test]
fn failed_images_keep_their_reason_in_body_footer_and_fullscreen() {
    for content in ["![](sample.gif)", "| Image |\n|---|\n| ![](sample.gif) |"] {
        let (dir, mut app) = setup(content);
        let path = dir.path().join("sample.gif");
        for (data, reason) in [
            (None, "[Image not found]"),
            (Some(b"invalid GIF"), "[Image decode failed]"),
        ] {
            if let Some(data) = data {
                fs::write(&path, data).unwrap();
            }
            wait(&mut app, |app, frame| {
                app.page().media_error == Some(reason) && frame.matches(reason).count() == 2
            });
            keys(&mut app, "m");
            wait(&mut app, |app, frame| {
                app.preview.is_some() && frame.contains(reason) && frame.contains("Image · 1/1")
            });
            keys(&mut app, "q");
        }
        image::RgbImage::new(8, 8).save(&path).unwrap();
        wait(&mut app, |app, frame| {
            app.page().media_error.is_none() && frame.contains('▀')
        });
    }
}

#[test]
fn refresh_reuses_the_index_for_identical_text_and_follows_changes_in_open_directories() {
    let (root, mut a) = setup("A\n\nB\n\nC");
    let sub = root.path().join("sub");
    fs::create_dir(&sub).unwrap();
    keys(&mut a, " ekl");
    let old = a.doc().text.clone();
    let before = a.doc().stamp;
    let replacement = root.path().join("replacement");
    fs::write(&replacement, old.as_bytes()).unwrap();
    fs::rename(replacement, &a.doc().path).unwrap();
    a.refresh();
    assert_ne!(a.doc().stamp, before);
    assert!(std::sync::Arc::ptr_eq(&a.doc().text, &old));
    let file = sub.join("new.md");
    fs::write(&file, "nested").unwrap();
    a.refresh();
    assert!(screen(&mut a).contains("new.md"));
    fs::remove_file(file).unwrap();
    a.refresh();
    assert!(!screen(&mut a).contains("new.md"));
}
