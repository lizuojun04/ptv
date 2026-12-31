use super::*;

fn back(a: &mut App) {
    key(a, Char('o'), Mods::CONTROL)
}
fn marked(a: &mut App) -> String {
    screen(a)
        .lines()
        .find(|line| line.contains(''))
        .unwrap_or_default()
        .to_string()
}

#[test]
fn follow_visible_links_and_return_across_files_and_window_histories() {
    let (t, mut a) = setup(&format!(
        "[go][guide] [source](main.rs#L37-L41) [bad](guide%201.md#missing)\n\n{}\n[guide]: guide%201.md#%E6%8C%87%E5%8D%97-1\n",
        "intro\n\n".repeat(40)
    ));
    fs::write(
        t.path().join("guide 1.md"),
        format!("# 指南\n\n{}## 指南\n\nEnd", "body\n\n".repeat(42)),
    )
    .unwrap();
    fs::write(
        t.path().join("main.rs"),
        (1..=80).map(|i| format!("item {i}\n")).collect::<String>(),
    )
    .unwrap();
    let old = a.id();
    keys(&mut a, "F");
    assert!(screen(&mut a).contains("LINK"));
    key(&mut a, Esc, Mods::NONE);
    keys(&mut a, "Fd");
    assert!(a.notice.contains("missing"));
    assert_eq!(a.docs.len(), 1);
    assert!(a.page().jumps.back.is_empty());
    keys(&mut a, "jki");
    let chosen = a.page().reader.cursor();
    keys(&mut a, "Fa");
    assert_ne!(a.id(), old);
    assert!(
        marked(&mut a).replace(' ', "").contains("指南"),
        "{}",
        screen(&mut a)
    );
    assert_eq!(a.docs.len(), 2);
    back(&mut a);
    assert_eq!(a.id(), old);
    assert_eq!(a.page().reader.cursor(), chosen);
    key(&mut a, Tab, Mods::NONE);
    assert_ne!(a.id(), old);
    back(&mut a);
    keys(&mut a, "qFs");
    assert!(marked(&mut a).contains("item 37"));
    assert!(a.page().jumps.forward.is_empty());
    key(&mut a, Char('w'), Mods::CONTROL);
    keys(&mut a, "v");
    back(&mut a);
    assert!(a.notice.contains("older"));
    key(&mut a, Char('l'), Mods::ALT);
    back(&mut a);
    assert_eq!(a.id(), old);
    key(&mut a, Char('i'), Mods::CONTROL);
    assert!(screen(&mut a).contains("item 37"));
    back(&mut a);
    a.close_doc(3);
    assert!(a.page().jumps.forward.is_empty());
}

#[test]
fn anchors_in_html_outline_and_return_to_exact_reference() {
    let (_, mut a) = setup(&format!(
        "See [here](#legacy) or <a href='#row'>there</a> and [last](#last).\n\n[^x] reference.\n\n{}<a name='legacy'></a>\n\nActual next\n\n<div><h1>Alpha</h1><h2 id='row'>Beta</h2><h2>Last</h2></div>\n\nSecond[^x]\n\n{}[^x]: My note",
        "body\n\n".repeat(35),
        "after\n\n".repeat(35)
    ));
    assert_eq!(a.doc().heads.len(), 3);
    for (keyseq, title) in [("Fa", "Actual next"), ("Fs", "Beta"), ("Fd", "Last")] {
        keys(&mut a, keyseq);
        assert!(marked(&mut a).contains(title), "{}", screen(&mut a));
        back(&mut a);
    }
    keys(&mut a, " oj");
    key(&mut a, Tab, Mods::NONE);
    assert_eq!(a.focus, Focus::Outline);
    assert!(marked(&mut a).contains("Beta"));
    keys(&mut a, "jo");
    assert!(marked(&mut a).contains("Last"));
    assert_eq!(a.focus, Focus::Page(a.win));
    keys(&mut a, " o");
    assert!(screen(&mut a).contains("Second[1]"));
    let prev = a.page().reader.top;
    keys(&mut a, "Fa");
    assert!(screen(&mut a).contains("[1] My note ↩"));
    keys(&mut a, "Fa");
    assert!(a.page().reader.top == prev);
    assert!(screen(&mut a).contains("Second[1]"));
}

#[test]
fn many_links_do_not_change_geometry_and_visual_ignores_f() {
    let text = (1..=32)
        .map(|i| format!("[第{i}](#key{i}) "))
        .collect::<String>()
        + "\n\n"
        + &"spacer\n\n".repeat(25)
        + &(1..=32)
            .map(|i| format!("## Key{i}\n\n"))
            .collect::<String>();
    let (_t, mut a) = setup(&text);
    let original = a.page().visible.clone();
    keys(&mut a, "vF");
    assert!(a.hints.is_none());
    keys(&mut a, "qqF");
    assert_eq!(original, a.page().visible);
    let buf = draw(&mut a, 118, 24);
    assert_eq!(buf[(2, 1)].symbol(), "a");
    assert_eq!(buf[(3, 1)].symbol(), "a");
    keys(&mut a, "s");
    assert!(a.hints.is_some());
    keys(&mut a, "a");
    assert!(marked(&mut a).contains("Key27"));
    back(&mut a);
    assert_eq!(a.page().reader.top.block, 0);
}

#[test]
fn preview_follows_only_rendered_html_not_literal_code() {
    let html = format!(
        "<a href='#dest'>go</a>{}<p id='dest'>Final</p>",
        "<p>filler</p>".repeat(40)
    );
    let (t, mut a) = setup(&format!("~~~html\n{html}\n~~~"));
    assert!(a.doc().anchors.entries().is_empty());
    keys(&mut a, "F");
    assert!(a.hints.is_none());
    for file in [None, Some(t.path().join("test.html"))] {
        if let Some(p) = file {
            fs::write(&p, &html).unwrap();
            a.open(&p, 0).unwrap();
        }
        keys(&mut a, "msF");
        assert!(a.hints.is_none());
        keys(&mut a, "sFa");
        assert!(marked(&mut a).contains("Final"), "{}", screen(&mut a));
        back(&mut a);
        assert!(screen(&mut a).contains("go (#dest)"));
        key(&mut a, Tab, Mods::NONE);
        assert!(screen(&mut a).contains("Final"));
        keys(&mut a, "q")
    }
}

#[test]
fn update_reindexes_targets_and_preserves_jump_origins() {
    let (t, mut a) = setup(&format!(
        "[go](#here)\n\n{}## Target {{#here}}",
        "alpha\n\n".repeat(30)
    ));
    keys(&mut a, "Fa");
    assert!(marked(&mut a).contains("Target"));
    let s = format!("inserted\n\n{}", a.doc().text.replace("Target", "New"));
    fs::write(t.path().join("a.md"), s).unwrap();
    a.refresh();
    back(&mut a);
    assert_eq!(a.page().reader.top.block, 1);
    keys(&mut a, "Fa");
    assert!(marked(&mut a).contains("New"));
    keys(&mut a, " fa");
    assert!(matches!(
        a.action,
        Some(Action::Find(external::picker::Find::Anchors))
    ));
}

#[test]
fn preview_cross_file_jumps_and_broken_links_are_reversible() {
    let (t, mut app) = setup("~~~html\n<a href='next.md#here'>Read</a>\n~~~");
    fs::write(
        t.path().join("next.md"),
        "## Heading {#here}\n\n[missing](no.md) [invalid](javascript:alert) [invalid line](#L99)\n",
    )
    .unwrap();
    keys(&mut app, "mFa");
    assert!(!app.previewing());
    assert!(screen(&mut app).contains("Heading"));
    let page = app.page().reader.top;
    for k in ["Fa", "Fs", "Fd"] {
        keys(&mut app, k);
        assert!(!app.notice.is_empty());
        assert!(app.page().reader.top == page);
        assert_eq!(app.page().jumps.back.len(), 1);
    }
    back(&mut app);
    assert!(app.previewing());
    assert!(screen(&mut app).contains("Read (next.md#here)"));
    key(&mut app, Tab, Mods::NONE);
    assert!(!app.previewing());
    assert!(screen(&mut app).contains("Heading"));
}

#[test]
fn outline_previews_do_not_displace_the_original_return_point() {
    let (_t, mut a) = setup(&format!(
        "# First\n\n{}<div><h2>A</h2><h3>B</h3></div>",
        "text\n\n".repeat(40)
    ));
    keys(&mut a, "jj oj");
    let prev = a.page().reader.top;
    key(&mut a, Tab, Mods::NONE);
    assert_eq!(a.page().current_heading(a.doc()), 1);
    keys(&mut a, "jo");
    assert_eq!(a.page().current_heading(a.doc()), 2);
    back(&mut a);
    assert!(prev == a.page().reader.top);
}

#[test]
fn prompts_only_cover_visible_links_even_after_horizontal_reflow() {
    let (_t, mut a) = setup(&format!(
        "[offscreen](#bad)\n\n{}[ok](#custom)\n\n{}### End {{#custom}}",
        "body\n\n".repeat(14),
        "body\n\n".repeat(32)
    ));
    keys(&mut a, "F");
    assert!(a.hints.is_some());
    a.resize_cells();
    assert!(a.hints.is_none());
    keys(&mut a, "15jFa");
    assert!(marked(&mut a).contains("End"));
    back(&mut a);
    assert_eq!((a.page().reader.top.block, a.page().reader.top.row), (7, 1));
}
