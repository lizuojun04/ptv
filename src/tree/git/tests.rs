use super::*;
use crate::tree::{Tree, icon};
use ratatui::{Terminal, backend::TestBackend};

#[test]
fn git_states_propagate_up_without_leaking_to_siblings() {
    let root = Path::new("/repo");
    let git = Git {
        marks: parse(root, b" M app/ui/views/a file.md\0 M app/ui/views/b\0 D app/ui/old\0?? app/new/\0!! app/ui/cache/\0?? sdk/a\0!! dist/\0"),
        ..Git::default()
    };
    for (p, expected) in [
        ("app", "󰺕󰸳"),
        ("app/ui", "󰺕"),
        ("app/ui/views", "󰺕"),
        ("app/ui/views/a file.md", "󰺕"),
        ("app/ui/views/other", ""),
        ("app/new/test/leaf", "󰸳"),
        ("app/ui/cache", "󱥸"),
        ("app/ui/cache/sub/index", "󱥸"),
        ("sdk/a", "󰸳"),
        ("sdk/b", ""),
        ("dist", "󱥸"),
        ("", ""),
    ] {
        let symbols: String = git.icons(&root.join(p)).map(|(s, _)| s).collect();
        assert_eq!(symbols, expected, "{p}");
    }
}

#[test]
fn rename_source_is_not_another_record_and_combined_states_are_ordered() {
    let root = Path::new("/repo");
    let git = Git {
        marks: parse(root, b"RM src/new\nname\0 M not-an-entry\0MM src/edited\0DU src/conflict\0A  src/added\0?? src/untracked\0"),
        ..Git::default()
    };
    assert_eq!(git.flags(&root.join("src/new\nname")), RENAMED | DIRTY);
    assert_eq!(git.flags(&root.join("not-an-entry")), 0);
    assert_eq!(git.flags(&root.join("src/edited")), STAGED | DIRTY);
    assert_eq!(git.flags(&root.join("src/conflict")), DELETED | MERGE);
    let icons: String = git.icons(&root.join("src")).map(|(s, _)| s).collect();
    assert_eq!(icons, "󰺕➜󰸳");
}

#[test]
fn only_changed_entries_have_signs_and_filter_preserves_focus() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("app")).unwrap();
    std::fs::create_dir(root.join("out")).unwrap();
    for file in ["a.md", "b.md", "out/binary"] {
        std::fs::write(root.join(file), "").unwrap();
    }
    let mut tree = Tree::new(root.to_owned(), true);
    tree.expanded.insert(root.join("out"));
    tree.refresh(Some(&root.join("b.md"))).unwrap();
    let (tx, rx) = mpsc::channel();
    tree.git.pending = Some(rx);
    tx.send(parse(
        root,
        b"!! out/\0 M a.md\0 M app/a\0 D app/sub/b\0?? app/d\0",
    ))
    .unwrap();
    assert!(tree.poll());
    let mut terminal = Terminal::new(TestBackend::new(40, 7)).unwrap();
    terminal
        .draw(|f| tree.draw(f, f.area(), true, root))
        .unwrap();
    let buf = terminal.backend().buffer();
    let row = |y| -> String {
        (0..40)
            .map(|x| buf[(x, y)].symbol())
            .collect::<String>()
            .trim_end()
            .to_owned()
    };
    let file = icon("a.md").0;
    assert_eq!(row(1), " ⏵  󰺕  󰸳 app");
    assert_eq!(row(2), format!("   {file} 󰺕 a.md"));
    assert_eq!(row(3), format!("   {file} b.md"));
    assert_eq!(row(4), "");
    for (x, color) in [(5, 0xffd700), (7, 0xdb4b4b), (9, 0x8aff8a)] {
        assert_eq!(buf[(x, 1)].fg, Color::from_u32(color));
    }
    tree.toggle_ignored();
    assert_eq!(tree.selected(), Some(root.join("b.md").as_path()));
    tree.step(-2);
    assert_eq!(tree.selected(), Some(root.join("out/binary").as_path()));
    tree.step(1);
    tree.toggle_ignored();
    assert_eq!(tree.selected(), Some(root.join("a.md").as_path()));
    tree.step(-1);
    assert_eq!(tree.selected(), Some(root.join("app").as_path()));
}
