use super::*;

const ACTIVE: Color = Color::from_u32(0xe99b68);
const MATCH: Color = Color::from_u32(0x153d40);

fn marked(a: &mut App, color: Color) -> String {
    draw(a, 118, 24)
        .content
        .iter()
        .take(118 * 23)
        .filter(|c| c.bg == color && c.symbol() != " ")
        .map(|c| c.symbol())
        .collect()
}
fn accept(a: &mut App) {
    wait(a, |a, _| !a.page().indexing());
    key(a, Enter, Mods::NONE);
    assert!(!a.page().finding(), "{}", screen(a));
}

#[test]
fn rendered_text_matches_across_styles_with_counts_history_and_paste() {
    let (_dir, mut a) = setup("# **Lake**shore\n\nLAKESHORE lakeshore\n\n**中文**匹配\n");
    let before = screen(&mut a);
    keys(&mut a, "/**");
    assert!(screen(&mut a).contains("0 / 0"));
    key(&mut a, Enter, Mods::NONE);
    assert!(a.page().finding());
    key(&mut a, Char('u'), Mods::CONTROL);
    a.paste("lakeshore\n".into()).unwrap();
    accept(&mut a);
    assert_eq!(marked(&mut a, ACTIVE), "Lakeshore");
    assert_eq!(marked(&mut a, MATCH), "LAKESHORElakeshore");
    keys(&mut a, "2n");
    assert!(screen(&mut a).contains("3 / 3"));
    keys(&mut a, "nN");
    assert_eq!(marked(&mut a, ACTIVE), "lakeshore");
    keys(&mut a, " l");
    assert_eq!(before, screen(&mut a));
    keys(&mut a, "/");
    key(&mut a, KeyCode::Up, Mods::NONE);
    accept(&mut a);
    assert!(screen(&mut a).contains("1 / 3"));
    keys(&mut a, "/Lake");
    assert!(screen(&mut a).contains("1 / 1"));
    keys(&mut a, "中文");
    key(&mut a, Char('u'), Mods::CONTROL);
    a.paste("中文匹配".into()).unwrap();
    assert_eq!(marked(&mut a, ACTIVE), "中文匹配");
    key(&mut a, Esc, Mods::NONE);
    assert_eq!(before, screen(&mut a));
}

#[test]
fn offscreen_matches_center_wrap_and_cancel_restores_visual_anchor() {
    let body = (0..600)
        .map(|i| {
            format!(
                "{} {i}\n\n",
                if i == 390 || i == 590 {
                    "needle"
                } else {
                    "paragraph"
                }
            )
        })
        .collect::<String>();
    let (_dir, mut a) = setup(&body);
    keys(&mut a, "/needle");
    accept(&mut a);
    let s = screen(&mut a);
    assert!(s.lines().nth(12).unwrap().contains("needle 390"), "{s}");
    keys(&mut a, "N");
    assert!(screen(&mut a).contains("needle 590"));
    keys(&mut a, "n");
    assert!(screen(&mut a).contains("needle 390"));
    keys(&mut a, " lggivjj");
    let origin = a.page().reader;
    keys(&mut a, "/590");
    wait(&mut a, |_, s| s.contains("590") && s.contains("1 / 1"));
    assert_eq!(a.page().reader.cursor(), Some(590));
    assert_eq!(a.page().reader.origin(), origin.origin());
    key(&mut a, Esc, Mods::NONE);
    assert_eq!(a.page().reader.top, origin.top);
    assert_eq!(a.page().reader.selected(), origin.selected());
    keys(&mut a, "/needle");
    accept(&mut a);
    keys(&mut a, "n l");
    assert_eq!(a.page().reader.cursor(), Some(590));
    assert_eq!(a.page().reader.origin(), origin.origin());
    assert!(!a.page().has_search());
}

#[test]
fn wrapped_chinese_code_and_table_map_to_cells_after_resize() {
    let (_dir, mut a) = setup(&format!(
        "{}测试组合\n\n```rust\nlet value = 42;\n```\n\n| Name | Value |\n|---|---|\n| 北岸 | **测试**组合 |\n",
        "a".repeat(111)
    ));
    keys(&mut a, "/测试组合");
    accept(&mut a);
    assert_eq!(marked(&mut a, ACTIVE), "测试组合");
    assert_eq!(marked(&mut a, MATCH), "测试组合");
    keys(&mut a, "n");
    draw(&mut a, 50, 16);
    while a.page().indexing() {
        a.tick();
    }
    let small = draw(&mut a, 50, 16);
    assert!(
        small
            .content
            .iter()
            .any(|c| c.symbol() == "测" && c.bg == ACTIVE)
    );
    wait(&mut a, |_, s| s.contains("2 / 2"));
    keys(&mut a, "/value");
    accept(&mut a);
    assert_eq!(marked(&mut a, ACTIVE), "value");
    assert_eq!(marked(&mut a, MATCH), "Value");
}

#[test]
fn file_and_body_highlights_are_independent_and_survive_updates() {
    let (dir, mut a) = setup("first text\n\nsecond text\n");
    keys(&mut a, "/text");
    accept(&mut a);
    keys(&mut a, "n e/a.md");
    key(&mut a, Enter, Mods::NONE);
    assert!(a.tree.has_search());
    assert!(a.page().has_search());
    keys(&mut a, " l");
    assert!(!a.tree.has_search());
    assert_eq!(marked(&mut a, ACTIVE), "text");
    keys(&mut a, " e");
    fs::write(
        dir.path().join("a.md"),
        "text before\n\nfirst text\n\nsecond text\n",
    )
    .unwrap();
    a.refresh();
    wait(&mut a, |_, s| s.contains("3 / 3"));
    keys(&mut a, "n");
    assert!(screen(&mut a).contains("1 / 3"));
    keys(&mut a, " l");
    assert!(marked(&mut a, MATCH).is_empty());
}

#[test]
fn horizontally_scrolled_tables_find_each_cell_once_and_reveal_columns() {
    for (name, sep) in [("a.csv", ","), ("a.tsv", "\t")] {
        let (dir, mut a) = setup("old");
        let path = dir.path().join(name);
        let header = (0..23)
            .map(|i| format!("column_{i:02}"))
            .collect::<Vec<_>>()
            .join(sep);
        let row = (0..23)
            .map(|i| match i {
                0 => "needleLEFT",
                22 => "needleRIGHT",
                _ => "between",
            })
            .collect::<Vec<_>>()
            .join(sep);
        fs::write(&path, format!("{header}\n{row}\n")).unwrap();
        a.open(&path, 0).unwrap();
        let first = screen(&mut a);
        assert!(!first.contains("needleRIGHT"));
        keys(&mut a, "/right");
        assert_eq!(marked(&mut a, ACTIVE), "RIGHT");
        key(&mut a, Esc, Mods::NONE);
        assert_eq!(screen(&mut a), first);
        keys(&mut a, "/needle");
        accept(&mut a);
        keys(&mut a, "n");
        let s = screen(&mut a);
        assert!(s.contains("2 / 2") && s.contains("needleRIGHT"), "{s}");
        assert_eq!(marked(&mut a, ACTIVE), "needle");
        keys(&mut a, "n");
        assert!(screen(&mut a).contains("needleLEFT"));
    }
}

#[test]
fn html_matches_only_expanded_text_and_other_documents_do_not_inherit_hits() {
    let (dir, mut a) = setup("first");
    let path = dir.path().join("index.html");
    fs::write(&path, "<html><head><title>hidden</title></head><body><h1 id='hidden'>Test</h1><details><summary>open</summary><p>hidden</p></details></body></html>").unwrap();
    a.open(&path, 0).unwrap();
    keys(&mut a, "/hidden");
    accept(&mut a);
    assert!(screen(&mut a).contains("1 / 1"));
    assert_eq!(marked(&mut a, ACTIVE), "hidden");
    keys(&mut a, "iG");
    key(&mut a, Enter, Mods::NONE);
    assert!(screen(&mut a).contains("0 / 0"));
    key(&mut a, Enter, Mods::NONE);
    assert_eq!(marked(&mut a, ACTIVE), "hidden");
    keys(&mut a, " j");
    assert!(!a.page().has_search());
}

#[test]
fn long_code_blocks_and_structured_files_use_the_painted_columns() {
    let (dir, mut a) = setup(&format!(
        "```text\n{}\n```\n",
        (0..500)
            .map(|i| format!("test row {i:03}\n"))
            .collect::<String>()
    ));
    keys(&mut a, "/row");
    accept(&mut a);
    keys(&mut a, "350n");
    assert!(screen(&mut a).contains("351 / 500"));
    assert_eq!(marked(&mut a, ACTIVE), "row");
    assert!(screen(&mut a).lines().nth(12).unwrap().contains("row 350"));
    for (name, text) in [
        ("a.json", r#"{"name":"needle"}"#),
        ("a.toml", "name='needle'"),
        ("a.yaml", "name: needle"),
        ("a.rs", "fn main() {\n\tlet needle = 42;\n}"),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, text).unwrap();
        a.open(&path, 0).unwrap();
        keys(&mut a, "/needle");
        accept(&mut a);
        assert_eq!(marked(&mut a, ACTIVE), "needle", "{name}");
    }
}

#[test]
fn search_does_not_fetch_offscreen_images() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/never.png", listener.local_addr().unwrap());
    let (dir, mut a) = setup(&format!(
        "visible\n\n{}![remote]({url})\n\n{}end target",
        "body\n\n".repeat(50),
        "body\n\n".repeat(50)
    ));
    keys(&mut a, "/");
    a.paste("target".into()).unwrap();
    accept(&mut a);
    assert_eq!(marked(&mut a, ACTIVE), "target");
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    let path = dir.path().join("many.txt");
    fs::write(&path, "word\n".repeat(50000)).unwrap();
    a.open(&path, 0).unwrap();
    keys(&mut a, "/wor");
    key(&mut a, Esc, Mods::NONE);
    assert!(!a.page().indexing());
    assert!(!a.page().has_search());
    assert_eq!(a.page().reader.top.block, 0);
}

#[test]
fn block_and_visual_start_at_the_hit_and_keep_the_occurrence() {
    let (_dir, mut a) = setup("first\n\nneedle needle\n\nmiddle\n\nlast needle\n\nmore");
    keys(&mut a, "/needle");
    accept(&mut a);
    keys(&mut a, "ni");
    assert_eq!(a.page().reader.cursor(), Some(1));
    keys(&mut a, "n");
    assert_eq!(a.page().reader.cursor(), Some(3));
    keys(&mut a, "qv");
    assert_eq!(a.page().reader.origin(), Some(3));
    keys(&mut a, "N");
    assert_eq!(a.page().reader.cursor(), Some(1));
    assert!(screen(&mut a).contains("2 / 3"));
    keys(&mut a, " l");
    assert_eq!(a.page().reader.selected(), 1..4);
}

#[test]
fn rename_reindexes_when_the_rendered_format_changes() {
    let (dir, mut a) = setup("**needle**\n\n# Next\n");
    keys(&mut a, "/needle");
    accept(&mut a);
    let old = dir.path().join("a.md");
    let new = dir.path().join("a.txt");
    fs::rename(&old, &new).unwrap();
    a.moved_files(&old, &new).unwrap();
    assert_eq!(marked(&mut a, ACTIVE), "needle");
    keys(&mut a, "/**");
    accept(&mut a);
    assert!(screen(&mut a).contains("1 / 2"));
}
