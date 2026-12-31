use super::*;

fn file(name: &str, text: &str) -> (tempfile::TempDir, App) {
    let (dir, mut app) = setup("Markdown");
    let path = dir.path().join(name);
    fs::write(&path, text).unwrap();
    app.open(&path, 0).unwrap();
    screen(&mut app);
    (dir, app)
}

#[test]
fn html_files_and_full_pages_in_markdown_share_selection_outline_hints_and_source() {
    let html = format!(
        "<!doctype html><html><head><title>hidden</title></head><body><nav><a href='#go'>next</a></nav><h1>Title</h1>{}<section id='go'><h2>Target</h2><details><summary>More</summary><p>Secret</p></details></section></body></html>",
        "<p>space</p>".repeat(24)
    );
    for name in ["index.HTML", "page.htm", "page.md"] {
        let (_dir, mut app) = file(name, &html);
        let view = screen(&mut app);
        assert!(view.contains("next (#go)") && view.contains("# Title"));
        assert!(!view.contains("<h1>") && !view.contains("hidden"));
        assert_eq!(app.doc().heads[1].block, 26);
        keys(&mut app, "Fa");
        assert!(screen(&mut app).contains("## Target"));
        key(&mut app, Char('o'), Mods::CONTROL);
        keys(&mut app, "iggvy");
        assert_eq!(
            app.block_register.as_deref(),
            Some("<nav><a href='#go'>next</a></nav>")
        );
        keys(&mut app, "jvy");
        assert_eq!(app.block_register.as_deref(), Some("<h1>Title</h1>"));
        keys(&mut app, "s");
        assert!(screen(&mut app).contains("<html>"));
        keys(&mut app, "s");
        assert!(!app.previewing());
        assert_eq!(app.page().reader.cursor(), Some(1));
        keys(&mut app, "G");
        key(&mut app, Enter, Mods::NONE);
        assert!(!screen(&mut app).contains("Secret"));
        key(&mut app, Enter, Mods::NONE);
        assert!(screen(&mut app).contains("Secret"));
    }
}

#[test]
fn same_line_html_edits_and_cross_section_deletes_leave_the_shell_in_place() {
    let html = "<html><body><section><h1>Title</h1><p>A</p></section><div><p>B</p><p>C</p></div></body></html>";
    let (_dir, mut app) = file("x.html", html);
    keys(&mut app, "iggjvjd");
    assert_eq!(
        &*app.doc().text,
        "<html><body><section><h1>Title</h1></section><div><p>C</p></div></body></html>"
    );
    assert_eq!(app.block_register.as_deref(), Some("<p>A</p>\n<p>B</p>"));
    keys(&mut app, "u");
    assert_eq!(app.doc().text.as_ref(), html);
    keys(&mut app, "ggji");
    wait(&mut app, |a, s| a.editing() && s.contains("<p>A</p>"));
    keys(&mut app, "llliXjkq");
    wait(&mut app, |a, _| !a.editing());
    assert_eq!(app.doc().text.as_ref(), html.replace(">A<", ">XA<"));
    keys(&mut app, "u");
    assert_eq!(&*app.doc().text, html);
}

#[test]
fn rendered_sheets_use_logical_records_and_open_the_selected_row() {
    for (name, sep) in [("x.csv", ","), ("x.tsv", "\t")] {
        let raw = format!("name{sep}n\r\n\"a\r\nb\"{sep}1\r\nend{sep}2\r\n");
        let (_dir, mut app) = file(name, &raw);
        let display = screen(&mut app);
        assert!(
            display.contains("│") && !display.contains("\"a"),
            "{display}"
        );
        assert_eq!(app.doc().blocks.len(), 3);
        keys(&mut app, "iggjy");
        assert_eq!(
            app.block_register.as_deref(),
            Some(format!("\"a\r\nb\"{sep}1").as_str())
        );
        keys(&mut app, "jm");
        assert!(screen(&mut app).contains("2/2 rows"));
        keys(&mut app, "qkdu");
        assert_eq!(&*app.doc().text, raw);
    }
}

#[test]
fn tree_blocks_are_editable_subtrees_and_reject_invalid_saves() {
    for (name, raw, unit) in [
        ("a.json", r#"{"x":1,"b":[2,3],"z":false}"#, r#""b":[2,3]"#),
        ("a.yml", "x: 1\nb: [2,3]\nz: false", "b: [2,3]"),
        ("a.toml", "x=1\nb=[2,3]\n[z]\nc=false", "b=[2,3]"),
    ] {
        let (_dir, mut app) = file(name, raw);
        let view = screen(&mut app);
        assert!(
            view.contains("[1]") && !view.contains(unit),
            "{name} {view}"
        );
        keys(&mut app, "iggjy");
        assert_eq!(app.block_register.as_deref(), Some(unit));
        keys(&mut app, "d");
        assert!(!app.doc().text.contains(unit));
        keys(&mut app, "u");
        assert_eq!(app.doc().text.as_ref(), raw);
        let mut change = Change::new(app.doc(), 1);
        assert!(change.save(&["[".into()]).is_err());
        assert_eq!(fs::read_to_string(&app.doc().path).unwrap(), raw);
    }
}

#[test]
fn standalone_graphics_default_to_rendered_then_return_from_source() {
    for (name, raw) in [
        ("plot.mmd", "graph TD; A-->B"),
        ("plot.mermaid", "graph TD; A-->B"),
        (
            "plot.svg",
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="30"><rect width="30" height="30" fill="red"/></svg>"#,
        ),
    ] {
        let (_dir, mut app) = file(name, raw);
        assert_eq!(app.doc().blocks.len(), 1);
        wait(&mut app, |_, s| s.contains('▀') || s.contains("│ A │"));
        keys(&mut app, "iys");
        assert_eq!(app.block_register.as_deref(), Some(raw));
        assert!(screen(&mut app).contains(&raw[..10]));
        keys(&mut app, "s");
        assert!(!app.previewing());
    }
}

#[test]
fn empty_document_and_compact_arrays_keep_container_boundaries() {
    let (_list, mut app) = file("list.json", "[1,[],3]");
    keys(&mut app, "iggjyp");
    assert_eq!(&*app.doc().text, "[1,[], [],3]");
    keys(&mut app, "uggvGdp");
    assert_eq!(&*app.doc().text, "[1,[],3]");
    let (_dir, mut app) = file("object.json", "{ \"key\": true }");
    keys(&mut app, "idp");
    assert_eq!(app.doc().raw(0), "\"key\": true");
    let (_dir, mut app) = file(
        "empty.html",
        "<html><head><title>X</title></head><body><p>Hi</p></body></html>",
    );
    keys(&mut app, "idp");
    assert_eq!(
        app.doc().text.as_ref(),
        "<html><head><title>X</title></head><body><p>Hi</p></body></html>"
    );
}

#[test]
fn source_and_block_selection_survive_external_html_update() {
    let (_dir, mut app) = file("page.html", "<h1>First</h1><p>Stay</p><p>Last</p>");
    keys(&mut app, "iggjs");
    fs::write(
        &app.doc().path,
        "<h1>New</h1><p>More</p><p>Stay</p><p>Last</p>",
    )
    .unwrap();
    app.refresh();
    assert!(screen(&mut app).contains("<h1>New</h1>"));
    keys(&mut app, "s");
    assert_eq!(app.page().reader.cursor(), Some(2));
    assert!(screen(&mut app).contains("# New"));
    assert_eq!(app.doc().heads[0].title, "New");
}

#[test]
fn resizing_and_scrolling_a_sheet_reuses_the_current_logical_record() {
    let header = (0..32)
        .map(|n| format!("{}{}", char::from(b'A' + n / 10), n % 10))
        .collect::<Vec<_>>()
        .join(",");
    let raw = format!("{header}\n{header}");
    let (_dir, mut app) = file("wide.csv", &raw);
    keys(&mut app, "iG");
    assert!(!screen(&mut app).contains("D1"));
    keys(&mut app, "31l");
    assert!(screen(&mut app).contains("D1"));
    keys(&mut app, "w");
    assert!(screen(&mut app).contains("A0") && screen(&mut app).contains("D1"));
    draw(&mut app, 22, 12);
    keys(&mut app, "y");
    assert_eq!(app.block_register.as_deref(), Some(header.as_str()));
}
