use super::*;

fn check(a: &App, text: &str, current: usize) {
    assert_eq!(&*a.doc().text, text);
    assert_eq!(fs::read_to_string(&a.doc().path).unwrap(), text);
    assert_eq!(a.page().select, Some(current));
}

#[test]
fn delete_paste_and_history_preserve_source_and_selection() {
    let block = "~~~rust\r\nlet s = \"中文\";\r\n~~~";
    let start = format!("# A\r\n\r\n{block}\r\n\r\n尾段\r\n");
    let (_dir, mut a) = setup(&start);
    keys(&mut a, "ijd");
    check(&a, "# A\r\n\r\n尾段\r\n", 1);
    keys(&mut a, "p");
    let moved = format!("# A\r\n\r\n尾段\r\n\r\n{block}\r\n");
    check(&a, &moved, 2);
    keys(&mut a, "u");
    check(&a, "# A\r\n\r\n尾段\r\n", 1);
    keys(&mut a, "u");
    check(&a, &start, 1);
    keys(&mut a, "r");
    key(&mut a, Char('r'), Mods::CONTROL);
    check(&a, &moved, 2);
    keys(&mut a, "d");
    check(&a, "# A\r\n\r\n尾段\r\n", 1);
    keys(&mut a, "u");
    check(&a, &moved, 2);
    keys(&mut a, "kdr");
    check(&a, &format!("# A\r\n\r\n{block}\r\n"), 1);
    assert_eq!(a.notice, "Nothing to redo");
}

#[test]
fn empty_block_and_tightly_spaced_neighbors() {
    let (_dir, mut a) = setup("甲\n# 标题\n乙");
    keys(&mut a, "ijd");
    check(&a, "甲\n\n乙", 1);
    keys(&mut a, "ujykp");
    check(&a, "甲\n# 标题\n\n乙\n\n乙", 2);
    keys(&mut a, "u");
    check(&a, "甲\n# 标题\n乙", 1);
    keys(&mut a, "ggddd");
    check(&a, "", 0);
    keys(&mut a, "dp");
    check(&a, "乙", 0);
    keys(&mut a, "uuuu");
    check(&a, "甲\n# 标题\n乙", 0);
}

#[test]
fn block_register_crosses_tabs_but_history_belongs_to_each_file() {
    let (dir, mut a) = setup("## 第一\n\n- one\n- two");
    let other = dir.path().join("other.md");
    fs::write(&other, "second\r\n").unwrap();
    keys(&mut a, "ijd");
    check(&a, "## 第一", 0);
    a.open(&other, 0).unwrap();
    keys(&mut a, "iup");
    check(&a, "second\r\n\r\n- one\r\n- two\r\n", 1);
    keys(&mut a, "u");
    check(&a, "second\r\n", 0);
    keys(&mut a, " kiu");
    check(&a, "## 第一\n\n- one\n- two", 1);
    keys(&mut a, " jiry");
    check(&a, "second\r\n\r\n- one\r\n- two\r\n", 1);
    assert_eq!(a.block_register.as_deref(), Some("- one\r\n- two"));
}

#[test]
fn another_split_can_undo_but_an_external_change_cannot_be_undone() {
    let (_dir, mut a) = setup("# title\n\nold");
    key(&mut a, Char('w'), Mods::CONTROL);
    keys(&mut a, "vid");
    assert_eq!(screen(&mut a).matches("title").count(), 0);
    key(&mut a, Char('l'), Mods::ALT);
    keys(&mut a, "iu");
    check(&a, "# title\n\nold", 0);
    assert_eq!(a.win, 1);
    assert_eq!(a.pages[&2].current(), 1);
    assert_eq!(screen(&mut a).matches("old").count(), 2);
    let path = a.doc().path.clone();
    fs::write(&path, "agent").unwrap();
    let err = a.key(KeyEvent::new(Char('r'), Mods::NONE)).unwrap_err();
    assert!(err.to_string().contains("externally"));
    assert_eq!(fs::read_to_string(&path).unwrap(), "agent");
    a.refresh();
    keys(&mut a, "ru");
    check(&a, "agent", 0);
}

#[test]
fn control_scroll_does_not_modify_blocks() {
    let text = "# heading\n\nbody\n\n## end\n";
    let (_dir, mut a) = setup(text);
    keys(&mut a, "i");
    key(&mut a, Char('d'), Mods::CONTROL);
    key(&mut a, Char('u'), Mods::CONTROL);
    assert_eq!(&*a.doc().text, text);
    assert!(a.block_register.is_none());
    assert!(a.histories.is_empty());
}

#[test]
fn outline_tab_keeps_focus_and_block_selection_in_the_active_pane() {
    let (_dir, mut a) = setup("# a\n\ntext\n\n## b\n\n## c");
    key(&mut a, Char('w'), Mods::CONTROL);
    keys(&mut a, "vi oj");
    key(&mut a, Tab, Mods::NONE);
    assert_eq!(a.focus, Focus::Outline);
    assert_eq!(a.page().select, Some(2));
    assert_eq!(a.pages[&1].current(), 0);
    keys(&mut a, "j");
    key(&mut a, Tab, Mods::NONE);
    assert_eq!(a.focus, Focus::Outline);
    assert_eq!(a.page().select, Some(3));
    keys(&mut a, "ko");
    assert_eq!(a.focus, Focus::Page(2));
    assert_eq!(a.page().select, Some(2));
}

#[test]
fn explorer_s_is_folder_only_and_path_chords_keep_the_file_register() {
    let (dir, mut a) = setup("first");
    let root = dir.path();
    let folder = root.join("中文");
    let file = folder.join("a.test.md");
    fs::create_dir_all(&folder).unwrap();
    fs::write(&file, "second").unwrap();
    keys(&mut a, " eys");
    assert_eq!(a.root(), root);
    keys(&mut a, "kl");
    assert_eq!(a.tree.selected(), Some(file.as_path()));
    assert_eq!(a.tree.path_text('r').unwrap(), "中文/a.test.md");
    keys(&mut a, "hs");
    assert_eq!(a.root(), folder);
    assert_eq!(a.focus, Focus::Tree);
    for (c, expected) in [
        ('c', file.to_str().unwrap()),
        ('d', folder.to_str().unwrap()),
        ('f', "a.test.md"),
        ('n', "a.test"),
        ('r', "a.test.md"),
    ] {
        assert_eq!(a.tree.path_text(c).unwrap(), expected);
        keys(&mut a, &format!("c{c}"));
        assert_eq!(a.notice, "Yanked");
        assert!(a.prompt.is_none());
        assert!(a.prefix.is_empty());
    }
    keys(&mut a, " e ep");
    assert_eq!(a.root(), folder);
    assert_eq!(fs::read_to_string(folder.join("a.md")).unwrap(), "first");
    keys(&mut a, "h");
    assert_eq!(a.root(), root);
    assert_eq!(a.tree.selected(), Some(folder.as_path()));
}

fn rail(b: &ratatui::buffer::Buffer, area: Rect) -> Vec<String> {
    (area.y..area.bottom())
        .map(|y| {
            let c = &b[(area.x, y)];
            assert_eq!(c.bg, Color::Reset);
            if c.symbol() != " " {
                assert_eq!(c.fg, Color::from_u32(0x55a99e));
            }
            c.symbol().trim_end().to_owned()
        })
        .collect()
}

#[test]
fn selection_dims_only_unselected_blocks_without_moving_text() {
    let (_dir, mut a) = setup("first  \nline\n\n~~~python\nx = 2\n~~~\n\n**third**\n\nnext");
    let before = draw(&mut a, 118, 24);
    let r = a.page().rect;
    for (action, markers, bright) in [
        ("i", ["⊙", "", "", "", "", "", "", "", ""], 0..2),
        ("vjj", ["○", "│", "│", "○", "│", "│", "│", "⊙", ""], 0..8),
        ("k", ["○", "│", "│", "⊙", "", "", "", "", ""], 0..6),
        ("jvvkk", ["⊙", "│", "│", "○", "│", "│", "│", "○", ""], 0..8),
        ("jj", ["", "", "", "", "", "", "", "⊙", ""], 7..8),
    ] {
        keys(&mut a, action);
        let b = draw(&mut a, 118, 24);
        assert_eq!(&rail(&b, r)[..9], markers);
        for y in r.y..r.bottom() {
            for x in r.x + 1..r.right() {
                let original = &before[(x, y)];
                let cell = &b[(x, y)];
                if bright.contains(&(y - r.y)) || original.symbol() == " " {
                    assert_eq!(cell, original);
                } else {
                    assert_eq!(cell.symbol(), original.symbol());
                    assert_eq!(cell.bg, original.bg);
                    assert_ne!(cell.fg, original.fg);
                }
            }
        }
        assert_eq!(b[(r.x + 2, r.y + 9)].fg, Color::Rgb(150, 161, 169));
    }
    keys(&mut a, "qq");
    assert_eq!(draw(&mut a, 118, 24), before);
}

#[test]
fn kitty_nodes_connect_in_both_directions_and_reuse_one_cursor_overlay() {
    use crate::graphics::{ANCHOR, Graphics};

    for mode in [Mode::Kitty, Mode::Tmux] {
        let (_dir, mut a) = setup("first\n\nsecond\n\nthird");
        a.library = Library::new(mode);
        let mut term = Terminal::new(TestBackend::new(64, 10)).unwrap();
        let mut graphics = Graphics::default();
        for (action, cursor) in [("v2j", 5), ("vv2k", 1), ("v", 1), ("q", 0)] {
            keys(&mut a, action);
            let mut images = vec![];
            term.draw(|f| a.draw(f, &mut images)).unwrap();
            let b = term.backend().buffer();
            let mut bytes = vec![];
            graphics.sync(&mut bytes, b.area, &images).unwrap();
            let output = String::from_utf8(bytes).unwrap();
            assert_eq!(output.contains("a=t,"), action == "v2j");
            if cursor == 0 {
                assert!(images.is_empty());
                assert!(output.contains("a=d,"));
                continue;
            }
            assert_eq!(images.len(), 1);
            assert_eq!(images[0].area, Rect::new(0, cursor, 1, 1));
            assert_eq!(b[(1, cursor)].symbol() == ANCHOR, mode == Mode::Tmux);
            if action == "v" {
                assert_eq!(b[(0, 1)].symbol(), "\u{f5ef}");
            } else {
                assert_eq!(
                    &rail(b, a.page().rect)[..5],
                    ["\u{f5f7}", "│", "\u{f5fb}", "│", "\u{f5f9}"]
                );
                assert_eq!(output.contains("H=-1"), mode == Mode::Tmux);
            }
        }
    }
}

#[test]
fn visual_rail_continues_through_the_viewport_edges() {
    let (_dir, mut a) = setup("first\n\nsecond\n\nthird\n\nfourth");
    keys(&mut a, "ivjj");
    let b = draw(&mut a, 48, 6);
    assert_eq!(rail(&b, a.page().rect), ["│", "○", "│", "⊙"]);
    keys(&mut a, "vvkk");
    let b = draw(&mut a, 48, 6);
    assert_eq!(rail(&b, a.page().rect), ["⊙", "│", "○", "│"]);
}

#[test]
fn entering_selection_does_not_rewind_a_partial_block_or_a_spacer() {
    let (_dir, mut a) = setup("top  \nmiddle  \nbottom\n\nnext");
    keys(&mut a, "j");
    for (action, index, y) in [("i", 0, 0), ("qjjv", 1, 1)] {
        keys(&mut a, action);
        assert_eq!(a.page().select, Some(index));
        assert_eq!(a.page().pos.block, 0);
        assert_eq!(a.page().pos.row, 1 + 2 * index);
        let b = draw(&mut a, 118, 24);
        assert_eq!(rail(&b, a.page().rect)[y], "⊙");
        assert_eq!(
            b[(2, a.page().rect.y + y as u16)].symbol(),
            if index == 0 { "m" } else { "n" }
        );
    }
}

#[test]
fn block_cursor_skips_spacers_and_stays_visible_inside_a_tall_block() {
    let (_dir, mut a) = setup(&"row\n\n".repeat(30));
    keys(&mut a, "i");
    key(&mut a, Char('d'), Mods::CONTROL);
    assert_eq!(a.page().select, Some(6));
    assert!(screen(&mut a).contains("⊙ row"));
    key(&mut a, Char('u'), Mods::CONTROL);
    assert_eq!(a.page().select, Some(0));

    let (_dir, mut a) = setup(&"row  \n".repeat(30));
    keys(&mut a, "i");
    key(&mut a, Char('d'), Mods::CONTROL);
    let b = draw(&mut a, 118, 24);
    let bars = rail(&b, a.page().rect);
    assert_eq!(bars[0], "⊙");
    assert!(bars[1..].iter().all(String::is_empty));
}

#[test]
fn read_v_starts_visual_at_the_current_block_without_opening_an_editor() {
    let (_dir, mut a) = setup("first\n\nsecond\n\nthird\n\nlast");
    assert!(screen(&mut a).contains("v visual"));
    keys(&mut a, "2jv");
    assert_eq!(a.page().visual_anchor, Some(1));
    assert_eq!(a.page().selected_blocks(), 1..2);
    assert!(screen(&mut a).contains("VISUAL · 1"));
    assert!(a.prepare_at.is_none() && a.editor.is_none());
    keys(&mut a, "2j");
    assert_eq!(a.page().selected_blocks(), 1..4);
    keys(&mut a, "k");
    assert_eq!(a.page().selected_blocks(), 1..3);
    key(&mut a, Esc, Mods::NONE);
    assert_eq!(a.page().visual_anchor, None);
    assert_eq!(a.page().select, Some(2));
    key(&mut a, Esc, Mods::NONE);
    assert!(screen(&mut a).contains("READ"));
    assert_eq!(a.page().pos.block, 0);
    keys(&mut a, "2jvky");
    assert_eq!(a.block_register.as_deref(), Some("first\n\nsecond"));
}

#[test]
fn visual_selection_tracks_cursor_in_both_directions_and_cancels_in_stages() {
    let (_dir, mut a) = setup("first\n\nsecond\n\nthird\n\nlast");
    keys(&mut a, "ijv2j");
    assert_eq!(a.page().selected_blocks(), 1..4);
    let rendered = screen(&mut a);
    assert!(rendered.contains("VISUAL · 3"), "{rendered}");
    assert_eq!(rendered.matches('⊙').count(), 1);
    assert!(rendered.contains("⊙ last"));
    let buf = draw(&mut a, 118, 24);
    for (_, y) in a.page().visible.iter().copied() {
        assert_eq!(buf[(2, a.page().rect.y + y as u16)].bg, Color::Reset);
    }
    keys(&mut a, "kgg");
    assert_eq!(a.page().selected_blocks(), 0..2);
    assert!(screen(&mut a).contains("⊙ first"));
    keys(&mut a, "v");
    assert_eq!(a.page().visual_anchor, None);
    assert_eq!(a.page().select, Some(0));
    assert!(screen(&mut a).contains("⊙ first"));
    keys(&mut a, "vGq");
    assert_eq!(a.page().selected_blocks(), 3..4);
    keys(&mut a, "vgg");
    key(&mut a, Esc, Mods::NONE);
    assert!(a.page().visual_anchor.is_none());
    assert_eq!(a.page().select, Some(0));
    key(&mut a, Esc, Mods::NONE);
    assert!(a.page().select.is_none());
}

#[test]
fn visual_yank_reverse_preserves_raw_markdown_and_pastes_below_range() {
    let middle = "## 标题\r\n\r\n\r\n~~~py\r\nprint('abc')\r\n~~~";
    let text = format!("head\r\n\r\n{middle}\r\n\r\nend\r\n");
    let (_dir, mut a) = setup(&text);
    keys(&mut a, "i2jvky");
    check(&a, &text, 1);
    assert!(a.page().visual_anchor.is_none());
    assert_eq!(a.block_register.as_deref(), Some(middle));
    keys(&mut a, "Gvkp");
    let new = format!("{text}\r\n{middle}\r\n");
    check(&a, &new, 4);
    assert!(a.page().visual_anchor.is_none());
    keys(&mut a, "vju");
    check(&a, &text, 3);
    assert!(a.page().visual_anchor.is_none());
    keys(&mut a, "vr");
    check(&a, &new, 4);
    assert!(a.page().visual_anchor.is_none());
}

#[test]
fn visual_delete_and_restore_middle_last_and_whole_document() {
    let text = "top\n# A\n\n- item\n- next\n\n## B\nbottom";
    let (_dir, mut a) = setup(text);
    keys(&mut a, "ijv2jd");
    check(&a, "top\n\nbottom", 1);
    assert_eq!(
        a.block_register.as_deref(),
        Some("# A\n\n- item\n- next\n\n## B")
    );
    assert!(a.page().visual_anchor.is_none());
    keys(&mut a, "u");
    check(&a, text, 1);
    keys(&mut a, "r");
    check(&a, "top\n\nbottom", 1);
    keys(&mut a, "uGvkd");
    check(&a, "top\n# A\n\n- item\n- next", 2);
    keys(&mut a, "u");
    check(&a, text, 3);
    keys(&mut a, "ggvGd");
    check(&a, "", 0);
    keys(&mut a, "p");
    check(&a, text, 0);
    keys(&mut a, "u");
    check(&a, "", 0);
    keys(&mut a, "u");
    check(&a, text, 0);
}

#[test]
fn visual_selection_is_per_pane_and_follows_external_insertions() {
    let (dir, mut a) = setup("one\n\ntwo\n\nthree\n\nfour");
    keys(&mut a, "ijvj");
    key(&mut a, Char('w'), Mods::CONTROL);
    keys(&mut a, "v");
    assert!(a.page().visual_anchor.is_none());
    fs::write(&a.doc().path, "new\n\none\n\ntwo\n\nthree\n\nfour").unwrap();
    a.refresh();
    key(&mut a, Char('l'), Mods::ALT);
    assert_eq!(a.page().selected_blocks(), 2..4);
    keys(&mut a, "y");
    assert_eq!(a.block_register.as_deref(), Some("two\n\nthree"));
    keys(&mut a, "vG");
    let other = dir.path().join("next.md");
    fs::write(&other, "other").unwrap();
    a.open(&other, 0).unwrap();
    assert!(a.page().visual_anchor.is_none());
    keys(&mut a, "ip");
    check(&a, "other\n\ntwo\n\nthree", 1);
}
