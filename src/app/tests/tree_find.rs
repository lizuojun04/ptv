use super::*;
use crate::{display::Display, palette::SELECT_BG};

const ACTIVE: Color = Color::from_u32(0xe99b68);
const MATCH: Color = Color::from_u32(0x153d40);

fn files(names: &[&str]) -> (tempfile::TempDir, App) {
    let (dir, mut app) = setup("# Document\n\nview is in the body, too.");
    for name in names {
        let file = dir.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, name).unwrap();
    }
    keys(&mut app, " egg");
    (dir, app)
}
fn label(a: &App) -> String {
    tree::name(a.tree.selected().unwrap())
}
fn accept(a: &mut App) {
    key(a, Enter, Mods::NONE);
    assert!(!a.tree.finding());
}
#[test]
fn only_expanded_rows_match_and_only_the_text_is_colored() {
    let (_dir, mut a) = files(&[
        "preview/hidden-view.md",
        "examples/preview.md",
        "notes.md",
        "view.rs",
        "preview.rs",
    ]);
    keys(&mut a, "lgg");
    let expanded = a.tree.expanded.clone();
    let before = draw(&mut a, 118, 24);
    keys(&mut a, "/view");
    accept(&mut a);
    assert_eq!(label(&a), "preview.md");
    assert!(screen(&mut a).contains("1 / 4"));
    keys(&mut a, "nn");
    assert_eq!(label(&a), "preview.rs");
    let b = draw(&mut a, 118, 24);
    assert_eq!(a.tree.expanded, expanded);
    let mut named = [String::new(), String::new()];
    for y in 0..23 {
        for x in 0..118 {
            let cell = &b[(x, y)];
            assert_eq!(cell.symbol(), before[(x, y)].symbol());
            if cell.bg == ACTIVE {
                assert_eq!(cell.fg, Color::from_u32(0x171b20));
                assert_eq!(b[(0, y)].bg, SELECT_BG);
                named[0].push_str(cell.symbol());
            } else if cell.bg == MATCH {
                assert_eq!(cell.fg, Color::from_u32(0x80dfcf));
                named[1].push_str(cell.symbol());
            }
        }
    }
    assert_eq!(named, ["view", "viewviewview"]);
    keys(&mut a, "n");
    assert_eq!(label(&a), "view.rs");
    keys(&mut a, "n");
    assert_eq!(label(&a), "preview.md");
    keys(&mut a, "N");
    assert_eq!(label(&a), "view.rs");
    keys(&mut a, " l");
    assert!(!a.tree.has_search());
    assert_eq!(a.focus, Focus::Tree);
    assert_eq!(label(&a), "view.rs");
    assert!(
        !draw(&mut a, 118, 24)
            .content
            .iter()
            .any(|c| [MATCH, ACTIVE].contains(&c.bg))
    );
}
#[test]
fn literal_search_paste_history_smart_case_and_cancel() {
    let (_dir, mut a) = files(&[
        "文档.a[1].md",
        "École.md",
        "éCOLE.txt",
        "ReadMe",
        "readme.md",
        "unchanged.txt",
    ]);
    keys(&mut a, "G");
    let origin = label(&a);
    keys(&mut a, "/文");
    a.paste("档.a[1]\n".into()).unwrap();
    assert_eq!(label(&a), "文档.a[1].md");
    key(&mut a, Esc, Mods::NONE);
    assert_eq!(label(&a), origin);
    keys(&mut a, "/éco");
    accept(&mut a);
    assert!(screen(&mut a).contains("1 / 2"));
    keys(&mut a, "/n");
    key(&mut a, Up, Mods::NONE);
    assert!(screen(&mut a).contains("/éco"));
    key(&mut a, Down, Mods::NONE);
    assert!(screen(&mut a).contains("/n▏"));
    key(&mut a, Char('u'), Mods::CONTROL);
    keys(&mut a, "Re");
    assert_eq!(label(&a), "ReadMe");
    assert!(screen(&mut a).contains("1 / 1"));
    keys(&mut a, "-not-found");
    assert!(screen(&mut a).contains("0 / 0"));
    key(&mut a, Enter, Mods::NONE);
    assert!(a.tree.finding());
    key(&mut a, Char('u'), Mods::CONTROL);
    keys(&mut a, "readmez");
    key(&mut a, Backspace, Mods::NONE);
    accept(&mut a);
    assert!(screen(&mut a).contains(" / 2"));
    let p = a.tree.selected().unwrap().to_owned();
    key(&mut a, Enter, Mods::NONE);
    assert_eq!(a.doc().path, p);
}
#[test]
fn all_occurrences_cycle_across_scrolled_rows_and_long_names() {
    let (dir, mut a) = files(&[
        "00-hit-hit.txt",
        "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz中文-hit.rs",
    ]);
    for i in 0..100 {
        fs::write(dir.path().join(format!("file-{i}.txt")), "").unwrap();
    }
    a.tree.refresh(None).unwrap();
    keys(&mut a, "gg/hit");
    accept(&mut a);
    keys(&mut a, "n");
    assert_eq!(label(&a), "00-hit-hit.txt");
    assert!(screen(&mut a).contains("2 / 3"));
    keys(&mut a, "n");
    assert!(label(&a).ends_with("中文-hit.rs"));
    let b = draw(&mut a, 57, 10);
    let hit: String = b
        .content
        .iter()
        .filter(|cell| cell.bg == ACTIVE)
        .map(|cell| cell.symbol())
        .collect();
    assert_eq!(hit, "hit");
    keys(&mut a, "gg2n");
    assert!(label(&a).ends_with("中文-hit.rs"));
    keys(&mut a, "kN");
    assert_eq!(label(&a), "00-hit-hit.txt");
    assert!(screen(&mut a).contains("2 / 3"));
}
#[test]
fn refresh_hidden_toggle_and_folder_expansion_update_results() {
    let (dir, mut a) = files(&[".hit", "hit-dir/nested-hit", "missing"]);
    keys(&mut a, "/hit");
    accept(&mut a);
    assert!(screen(&mut a).contains("1 / 2"));
    keys(&mut a, ".");
    assert!(screen(&mut a).contains("1 / 1"));
    key(&mut a, Enter, Mods::NONE);
    assert_eq!(label(&a), "nested-hit");
    assert!(screen(&mut a).contains("2 / 2"));
    fs::write(dir.path().join("added-hit"), "").unwrap();
    a.tree.refresh(None).unwrap();
    assert_eq!(label(&a), "nested-hit");
    assert!(screen(&mut a).contains("2 / 3"));
    keys(&mut a, "n");
    assert_eq!(label(&a), "added-hit");
    fs::remove_file(dir.path().join("added-hit")).unwrap();
    a.tree.refresh(None).unwrap();
    keys(&mut a, "n");
    assert_eq!(label(&a), "hit-dir");
    keys(&mut a, "h");
    assert!(screen(&mut a).contains("1 / 1"));
}
#[test]
fn incremental_search_matches_full_frame_and_leaves_reading_pane_untouched() {
    let (_dir, mut a) = files(&["01-view-view.rs", "02-view.rs", "other.md"]);
    let mut term = Terminal::new(TestBackend::new(112, 22)).unwrap();
    let mut display = Display::default();
    display.draw(&mut term, &mut a, &mut vec![]).unwrap();
    for k in [
        Char('/'),
        Char('v'),
        Char('i'),
        Backspace,
        Enter,
        Char('n'),
        Char('N'),
        Char('l'),
    ] {
        if k == Char('l') {
            a.key(KeyEvent::new(Char(' '), Mods::NONE)).unwrap();
        }
        a.key(KeyEvent::new(k, Mods::NONE)).unwrap();
        assert!(
            display
                .draw(&mut term, &mut a, &mut vec![])
                .unwrap()
                .is_none(),
            "{k:?}"
        );
        let b = draw(&mut a, 112, 22);
        assert_eq!(term.backend().buffer(), &b, "{k:?}");
    }
}

#[test]
fn refresh_preserves_the_occurrence_within_a_name() {
    let (dir, mut a) = files(&["file-hit-hit.md"]);
    keys(&mut a, "/hit");
    accept(&mut a);
    keys(&mut a, "n");
    assert!(screen(&mut a).contains("2 / 2"));
    fs::write(dir.path().join("before-hit.md"), "").unwrap();
    a.tree.refresh(None).unwrap();
    assert_eq!(label(&a), "file-hit-hit.md");
    assert!(screen(&mut a).contains("3 / 3"));
    keys(&mut a, "n");
    assert_eq!(label(&a), "before-hit.md");
}

#[test]
fn git_ignored_entries_and_copy_shortcuts_respect_search() {
    let (dir, mut a) = files(&["needle.rs", "needle.tmp"]);
    fs::write(dir.path().join(".gitignore"), "*.tmp\n").unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status()
            .unwrap()
            .success()
    );
    a.tree.refresh(None).unwrap();
    keys(&mut a, "/needle");
    accept(&mut a);
    wait(&mut a, |_, s| {
        s.contains("1 / 1") && !s.contains("needle.tmp")
    });
    keys(&mut a, "I");
    assert!(screen(&mut a).contains("1 / 2"));
    keys(&mut a, "c");
    assert!(screen(&mut a).contains("n stem"));
    assert_eq!(a.tree.path_text('n').as_deref(), Some("needle"));
    key(&mut a, Esc, Mods::NONE);
    assert!(screen(&mut a).contains("1 / 2"));
}
