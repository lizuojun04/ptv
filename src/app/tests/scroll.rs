use super::*;

fn cursor_y(a: &App) -> isize {
    a.page()
        .visible
        .iter()
        .find(|(i, _)| *i == a.page().current())
        .unwrap()
        .1
}

fn top(a: &App) -> usize {
    a.page().pos.block * 2 + a.page().pos.row
}

#[test]
fn block_and_visual_scroll_only_past_the_inner_edges() {
    for enter in ["i", "v", "iv"] {
        let (_dir, mut a) = setup(&"row\n\n".repeat(60));
        keys(&mut a, enter);
        let start = if enter == "v" { 0 } else { 5 };
        assert_eq!(a.page().current(), start);
        keys(&mut a, &format!("{}j", 8 - start));
        assert_eq!((cursor_y(&a), top(&a)), (16, 0));
        key(&mut a, Down, Mods::NONE);
        assert_eq!((cursor_y(&a), top(&a)), (17, 1));
        keys(&mut a, "j");
        assert_eq!((cursor_y(&a), top(&a)), (17, 3));
        keys(&mut a, "6k");
        assert_eq!((cursor_y(&a), top(&a)), (5, 3));
        key(&mut a, Up, Mods::NONE);
        assert_eq!((cursor_y(&a), top(&a)), (4, 2));
        assert_eq!(a.page().visual_anchor, (enter != "i").then_some(start));
    }
}

#[test]
fn margin_is_one_fifth_of_content_rows_including_small_panes() {
    let (_dir, mut a) = setup(&"row\n\n".repeat(70));
    for h in [4, 5, 9, 10, 14, 15, 20, 34] {
        draw(&mut a, 118, h + 2);
        assert_eq!(a.page().rect.height, h);
        for (input, y) in [
            ("ggv35j", h - 1 - h / 5),
            ("20k", h / 5),
            ("G", h - 1),
            ("gg", 0),
        ] {
            for c in input.chars() {
                a.key(KeyEvent::new(Char(c), Mods::NONE)).unwrap();
                draw(&mut a, 118, h + 2);
            }
            assert_eq!(
                cursor_y(&a),
                isize::try_from(y).unwrap(),
                "height={h} after {input}"
            );
        }
        keys(&mut a, "qq");
    }
}

#[test]
fn entering_mid_document_moves_forward_without_rewinding_and_tracks_reverse_selection() {
    let (_dir, mut a) = setup(&"row\n\n".repeat(80));
    keys(&mut a, "40jv");
    assert_eq!(a.page().visual_anchor, Some(20));
    keys(&mut a, "j");
    assert_eq!((cursor_y(&a), top(&a)), (2, 40));
    keys(&mut a, "3k");
    assert_eq!((cursor_y(&a), top(&a)), (4, 32));
    assert_eq!(a.page().selected_blocks(), 18..21);
    keys(&mut a, "zz");
    assert_eq!((cursor_y(&a), top(&a)), (10, 26));
    assert_eq!(a.page().selected_blocks(), 18..21);
    key(&mut a, Char('d'), Mods::CONTROL);
    assert_eq!((a.page().current(), cursor_y(&a)), (24, 10));
    keys(&mut a, "f");
    assert_eq!((a.page().current(), cursor_y(&a)), (35, 10));
    keys(&mut a, "b");
    key(&mut a, Char('u'), Mods::CONTROL);
    assert_eq!(a.page().selected_blocks(), 18..21);
    assert_eq!(cursor_y(&a), 10);
}

#[test]
fn rendered_height_controls_margins_and_tall_blocks_can_be_paged() {
    for (len, expected) in [(5, 13), (18, 2), (22, 0), (40, 0)] {
        let text = format!(
            "{}{}\n{}",
            "before\n\n".repeat(12),
            "line  \n".repeat(len),
            "after\n\n".repeat(20)
        );
        let (_dir, mut a) = setup(&text);
        keys(&mut a, "v12j");
        assert_eq!(cursor_y(&a), expected, "{len} rows");
        if len > 11 {
            key(&mut a, Char('d'), Mods::CONTROL);
            if len > 22 {
                assert_eq!((a.page().current(), cursor_y(&a)), (12, -11));
                keys(&mut a, "j");
            }
            assert_eq!(a.page().current(), 13);
            keys(&mut a, "k");
            assert_eq!(cursor_y(&a), expected.min(4));
        }
    }
}

#[test]
fn splitting_and_restoring_a_window_recalculates_the_visual_margin() {
    let (_dir, mut a) = setup(&"row\n\n".repeat(60));
    keys(&mut a, "v20j");
    assert_eq!(cursor_y(&a), 17);
    key(&mut a, Char('w'), Mods::CONTROL);
    keys(&mut a, "s");
    key(&mut a, Char('j'), Mods::ALT);
    let h = a.page().rect.height as isize;
    assert!(h < 22);
    assert_eq!(cursor_y(&a), h - 1 - h / 5);
    keys(&mut a, "8k");
    assert_eq!(cursor_y(&a), h / 5);
    key(&mut a, Char('w'), Mods::CONTROL);
    keys(&mut a, "o");
    assert_eq!(cursor_y(&a), 4);
    assert_eq!(a.page().selected_blocks(), 0..13);
}

#[test]
fn paging_in_a_tall_final_block_stops_at_the_last_full_view() {
    let (_dir, mut a) = setup(&"line  \n".repeat(30));
    keys(&mut a, "vf");
    assert_eq!(cursor_y(&a), -8);
    keys(&mut a, "f");
    assert_eq!(cursor_y(&a), -8);
    keys(&mut a, "b");
    assert_eq!(cursor_y(&a), 0);
}

#[test]
fn read_i_uses_rendered_rows_after_scrolling_and_does_not_reposition_the_page() {
    let text = format!(
        "{}{}\n{}",
        "intro\n\n".repeat(16),
        "long  \n".repeat(30),
        "end\n\n".repeat(20)
    );
    let (_dir, mut a) = setup(&text);
    keys(&mut a, "24j");
    let rows = a.page().visible.clone();
    keys(&mut a, "i");
    assert_eq!((a.page().current(), cursor_y(&a)), (16, 8));
    assert_eq!(rows, a.page().visible);
    keys(&mut a, "qj");
    let rows = a.page().visible.clone();
    keys(&mut a, "i");
    assert_eq!((a.page().current(), cursor_y(&a)), (16, 7));
    assert_eq!(rows, a.page().visible);
    keys(&mut a, "q12ji");
    assert_eq!((a.page().current(), cursor_y(&a)), (16, -5));
    keys(&mut a, "j");
    assert_eq!((a.page().current(), cursor_y(&a)), (17, 17));
}

#[test]
fn read_i_uses_the_middle_of_short_content_and_prefers_the_block_above_a_gap() {
    let (_dir, mut a) = setup("A\n\nB\n\nC\n\nD");
    keys(&mut a, "i");
    assert_eq!(a.page().select, Some(1));
    keys(&mut a, "q2ji");
    assert_eq!(a.page().select, Some(2));
    keys(&mut a, "q3ji");
    assert_eq!(a.page().select, Some(3));
}
