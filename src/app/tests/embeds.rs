use super::*;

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
    assert_eq!(app.page().select, Some(1));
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
fn html_document_in_markdown_survives_blank_lines_and_external_edits() {
    let (dir, mut app) = setup(
        "<!doctype html>\n<html><body><h1>Title</h1>\n\n    <section><button>Send</button></section></body></html>",
    );
    assert_eq!(app.doc().blocks.len(), 1);
    assert!(screen(&mut app).contains("[ Send ]"));
    keys(&mut app, "ms");
    assert!(screen(&mut app).contains("<button>Send</button>"));
    fs::write(dir.path().join("a.md"), "~~~yaml\nchanged: true\n~~~").unwrap();
    app.refresh();
    let view = screen(&mut app);
    assert!(view.contains("└─ changed"), "{view}");
}

#[test]
fn malformed_data_and_text_only_anchors_can_open_source() {
    let (_, mut app) = setup("<a id='first'></a>\n\n~~~json\n{bad:\n~~~");
    keys(&mut app, "iggms");
    let s = screen(&mut app);
    assert!(s.contains("<a id='first'></a>"), "{s}");
    keys(&mut app, "n");
    assert!(screen(&mut app).contains("{bad:"));
    keys(&mut app, "s");
    assert!(screen(&mut app).contains("{bad:"));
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
        keys(&mut app, "m");
        let page = screen(&mut app);
        assert!(page.contains(rich), "{name} {page}");
        keys(&mut app, "s");
        assert!(screen(&mut app).contains(&raw.lines().next().unwrap().replace('\t', "    ")));
        keys(&mut app, "m");
    }
}
