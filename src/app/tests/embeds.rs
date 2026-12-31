use super::*;

fn check_text_margins(app: &mut App, w: u16, h: u16) -> ratatui::buffer::Buffer {
    let buf = draw(app, w, h);
    let blank = |x, y| buf[(x, y)].symbol() == " ";
    assert!((0..w).all(|x| blank(x, 0)));
    for y in 1..h - 1 {
        assert!([0, 1, w - 2, w - 1].into_iter().all(|x| blank(x, y)));
    }
    assert!((2..w - 2).any(|x| !blank(x, 1)));
    assert!(!blank(0, h - 1));
    buf
}

#[test]
fn highlighted_and_plain_code_keep_margins_when_scrolled_or_resized() {
    for lang in ["python", "rust", "bash", "text", ""] {
        let (_dir, mut app) = setup(&format!(
            "~~~{lang}\nprint(1234567890)\n    indented\nthird\nfourth\n~~~"
        ));
        keys(&mut app, "m");
        for _ in 0..2 {
            let buf = check_text_margins(&mut app, 20, 6);
            assert_eq!(buf[(2, 1)].symbol(), "p");
            assert_eq!(buf[(6, 2)].symbol(), "i");
            assert_eq!(buf[(2, 4)].symbol(), "f");
            app.key(KeyEvent::new(Char('l'), Mods::NONE)).unwrap();
            let buf = check_text_margins(&mut app, 20, 6);
            assert_eq!(buf[(17, 1)].symbol(), ")");
            app.key(KeyEvent::new(Char('0'), Mods::NONE)).unwrap();
            app.key(KeyEvent::new(Char('G'), Mods::NONE)).unwrap();
            let buf = check_text_margins(&mut app, 12, 4);
            assert_eq!(buf[(2, 2)].symbol(), "f");
            keys(&mut app, "gs");
        }
    }
}

#[test]
fn rendered_documents_and_graphic_sources_use_the_same_text_area() {
    for (lang, content) in [
        ("html", "<p>Example paragraph that wraps</p>"),
        ("json", r#"{"a":"Long value that wraps"}"#),
        ("yaml", "key: value"),
        ("toml", "key = 1"),
        ("svg", "<svg width='40' height='20'></svg>"),
        ("mermaid", "graph TD; A-->B"),
        ("math", "x=1234567890"),
    ] {
        let (_dir, mut app) = setup(&format!("~~~{lang}\n{content}\n~~~"));
        keys(&mut app, "m");
        if !matches!(lang, "svg" | "mermaid" | "math") {
            let view = check_text_margins(&mut app, 24, 7);
            assert_ne!(view[(2, 1)].symbol(), " ");
        }
        keys(&mut app, "s");
        let source = check_text_margins(&mut app, 24, 7);
        assert!(content.starts_with(source[(2, 1)].symbol()));
        assert_ne!(source[(2, 1)].symbol(), " ");
    }
}

#[test]
fn grid_cursor_details_and_source_share_margins() {
    for (lang, sep) in [("csv", ","), ("tsv", "\t")] {
        let (_dir, mut app) = setup(&format!(
            "~~~{lang}\nid{sep}name\n1{sep}abcdefghijklmnopqrstuvw\n~~~"
        ));
        keys(&mut app, "ml");
        let table = check_text_margins(&mut app, 30, 8);
        assert!(table.content.iter().any(|cell| {
            cell.symbol() == "a" && cell.modifier.contains(ratatui::style::Modifier::REVERSED)
        }));
        key(&mut app, KeyCode::Enter, Mods::NONE);
        let detail = check_text_margins(&mut app, 18, 6);
        assert_eq!(detail[(2, 1)].symbol(), "a");
        assert_eq!(detail[(2, 2)].symbol(), "o");
        keys(&mut app, "qs");
        let source = check_text_margins(&mut app, 18, 6);
        assert_eq!(source[(2, 1)].symbol(), "i");
    }
}

#[test]
fn m_opens_the_selected_item_and_cycles_all_kinds_in_source_order() {
    let (_, mut app) = setup(
        "Intro\n\n~~~html\n<h2>First</h2>\n~~~\n\n~~~csv\ncol,x\n1,2\n~~~\n\n~~~json\n{\"nested\":true}\n~~~\n\n~~~yaml\nkey: test\n~~~\n\n~~~toml\nval = 1\n~~~\n\n~~~python\nprint(42)\n~~~\n\n~~~math\nx=3\n~~~\n\n~~~mermaid\ngraph TD;A-->B\n~~~\n\n~~~svg\n<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'><circle cx='5' cy='5' r='4'/></svg>\n~~~",
    );
    let body = screen(&mut app);
    assert!(body.contains("<h2>First</h2>"));
    assert!(!body.contains("col,x"));
    keys(&mut app, "iggjm");
    let rich = screen(&mut app);
    assert!(
        rich.contains("HTML · 1/9") && rich.contains("## First"),
        "{rich}"
    );
    keys(&mut app, "s");
    assert!(screen(&mut app).contains("<h2>First</h2>"));
    for (label, rendered, source) in [
        ("CSV · 2/9", "1/1 rows", "col,x"),
        ("JSON · 3/9", "└─ nested", "{\"nested\":true}"),
        ("YAML · 4/9", "└─ key", "key: test"),
        ("TOML · 5/9", "└─ val", "val = 1"),
        ("python · 6/9", "print(42)", "print(42)"),
        ("Formula · 7/9", "", "x=3"),
        ("Mermaid · 8/9", "", "graph TD"),
        ("SVG · 9/9", "", "<svg"),
    ] {
        keys(&mut app, "n");
        let page = screen(&mut app);
        assert!(
            page.contains(label) && page.contains(rendered),
            "{label} {page}"
        );
        keys(&mut app, "s");
        let plain = screen(&mut app);
        assert!(plain.contains(source), "{label} {plain}");
    }
    keys(&mut app, "n");
    assert!(screen(&mut app).contains("## First"));
    keys(&mut app, "pm");
    assert!(!app.previewing());
    assert_eq!(app.page().reader.cursor(), Some(1));
}

#[test]
fn sheet_navigation_preserves_cursor_on_source_toggle_and_resize() {
    let data = (1..=200)
        .map(|i| format!("{i}\titem-{i}\tfield-{i}\n"))
        .collect::<String>();
    let (_, mut app) = setup(&format!("~~~tsv\nid\tname\tfield\n{data}~~~"));
    keys(&mut app, "mG$l");
    let grid = screen(&mut app);
    assert!(
        grid.contains("200/200 rows  3/3 cols") && grid.contains("field-200"),
        "{grid}"
    );
    keys(&mut app, "wss");
    assert!(screen(&mut app).contains("200/200 rows  3/3 cols  Wrap"));
    draw(&mut app, 20, 8);
    key(&mut app, KeyCode::Enter, Mods::NONE);
    assert!(screen(&mut app).contains("field-200"));
    key(&mut app, KeyCode::Esc, Mods::NONE);
    assert!(app.previewing());
    keys(&mut app, "gg0");
    key(&mut app, Char('d'), Mods::CONTROL);
    assert!(!screen(&mut app).contains("  1/200 rows"));
    keys(&mut app, "sG");
    assert!(screen(&mut app).contains("200    item-200    field-200"));
    keys(&mut app, "q");
    assert!(!app.previewing());
}

#[test]
fn html_document_in_markdown_stays_in_the_body_across_external_edits() {
    let (dir, mut app) = setup(
        "<!doctype html>\n<html><body><h1>Title</h1>\n\n    <section><button>Send</button></section></body></html>",
    );
    assert_eq!(app.doc().blocks.len(), 2);
    assert!(screen(&mut app).contains("[ Send ]"));
    keys(&mut app, "m");
    assert!(!app.previewing());
    fs::write(dir.path().join("a.md"), "~~~yaml\nchanged: true\n~~~").unwrap();
    app.refresh();
    keys(&mut app, "m");
    let view = screen(&mut app);
    assert!(view.contains("└─ changed"), "{view}");
    fs::write(dir.path().join("a.md"), "<p>Updated</p>").unwrap();
    app.refresh();
    assert!(!app.previewing());
    assert!(screen(&mut app).contains("Updated"));
}

#[test]
fn empty_anchors_do_not_hide_the_nearest_malformed_data_preview() {
    let (_, mut app) = setup("<a id='first'></a>\n\n~~~json\n{bad:\n~~~");
    keys(&mut app, "iggm");
    assert!(screen(&mut app).contains("JSON · 1/1"));
    assert!(screen(&mut app).contains("{bad:"));
    keys(&mut app, "s");
    assert!(screen(&mut app).contains("{bad:"));
}

#[test]
fn inline_markup_and_inline_math_never_open_a_gallery() {
    let (_, mut app) = setup(
        "Read <strong>this</strong> with $x=1$ and \\(y=2\\).\n\n|A|B|\n|-|-|\n|$a$|<em>inline</em>|",
    );
    let body = screen(&mut app);
    assert!(body.contains("this") && body.contains("inline"));
    keys(&mut app, "m");
    assert!(!app.previewing());
    assert_eq!(app.notice, "No preview in this document");
}

#[test]
fn html_media_display_math_and_fences_cycle_without_inline_items() {
    let (_dir, mut app) = setup(
        "<section><img src='a.png' alt='photo'></section>\n\nA $b$ and $$first$$.\n\n\
         |A|B|C|\n|-|-|-|\n|$inline$|$$second$$|![photo](b.png)|\n\n\
         ~~~html\n<p>Page</p>\n~~~",
    );
    keys(&mut app, "m");
    assert!(screen(&mut app).contains("Image · 1/5"));
    for (index, formula) in [(2, "first"), (3, "second")] {
        keys(&mut app, "ns");
        let page = screen(&mut app);
        assert!(
            page.contains(&format!("Formula · {index}/5")) && page.contains(formula),
            "{page}"
        );
    }
    keys(&mut app, "n");
    assert!(screen(&mut app).contains("Image · 4/5"));
    keys(&mut app, "n");
    assert!(screen(&mut app).contains("HTML · 5/5"));
    keys(&mut app, "n");
    assert!(screen(&mut app).contains("Image · 1/5"));
    keys(&mut app, "p");
    assert!(screen(&mut app).contains("HTML · 5/5"));
}

#[test]
fn fenced_html_loads_relative_images_only_in_preview_and_tracks_replacement() {
    let (dir, mut app) =
        setup("~~~html\n<article><img src='local.png' alt='local'></article>\n~~~");
    assert!(!app.library.busy());
    assert!(screen(&mut app).contains("<img"));
    keys(&mut app, "m");
    wait(&mut app, |_, s| s.contains("Image not found"));
    image::RgbImage::new(16, 16)
        .save(dir.path().join("local.png"))
        .unwrap();
    wait(&mut app, |_, s| s.contains("▀"));
    keys(&mut app, "s");
    assert!(screen(&mut app).contains("src='local.png'"));
    keys(&mut app, "s");
    assert!(screen(&mut app).contains("▀"));
}

#[test]
fn standalone_text_files_use_the_same_previews() {
    let (dir, mut app) = setup("intro");
    for (name, raw, rich) in [
        ("data.csv", "a,b\n1,two", "1/1 rows"),
        ("page.html", "<h1>Result</h1>", "# Result"),
        ("doc.json", "{\"ok\": true}", "└─ ok"),
        ("nested.yml", "value: ready", "└─ value"),
        ("test.toml", "key = 42", "└─ key"),
        ("log.tsv", "id\tvalue\n1\ttwo", "1/1 rows"),
    ] {
        let file = dir.path().join(name);
        fs::write(&file, raw).unwrap();
        app.open(&file, 0).unwrap();
        let body = screen(&mut app);
        let expected = if name.ends_with("sv") { "two" } else { rich };
        assert!(body.contains(expected), "{name} {body}");
        keys(&mut app, "m");
        let page = screen(&mut app);
        assert!(page.contains(rich), "{name} {page}");
        keys(&mut app, "s");
        assert!(screen(&mut app).contains(&raw.lines().next().unwrap().replace('\t', "    ")));
        keys(&mut app, "m");
    }
}
