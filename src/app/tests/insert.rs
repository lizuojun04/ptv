use super::*;
use crate::doc::stamp;

#[test]
fn blank_lines_belong_to_exactly_one_editor_and_survive_copy_delete_undo() {
    let text = "\nA\n\n\n\n\n\nB\n\n\n\n\nC\n\n\n";
    let (_dir, mut a) = setup(text);
    assert_eq!(a.doc().blocks.len(), 3);
    for (i, expected) in ["\nA\n\n\n\n", "B\n\n\n", "C\n\n"].iter().enumerate() {
        assert_eq!(Change::new(a.doc(), i).source(), *expected);
    }
    keys(&mut a, "iy");
    assert_eq!(a.block_register.as_deref(), Some("B\n\n\n"));
    keys(&mut a, "p");
    assert_eq!(
        &*a.doc().text,
        "\nA\n\n\n\n\n\nB\n\n\n\n\nB\n\n\n\n\nC\n\n\n"
    );
    assert_eq!(a.page().reader.current(), 2);
    keys(&mut a, "d");
    assert_eq!(&*a.doc().text, text);
    keys(&mut a, "kvky");
    assert_eq!(a.block_register.as_deref(), Some("\nA\n\n\n\n\n\nB\n\n\n"));
    keys(&mut a, "jvjd");
    assert_eq!(&*a.doc().text, "\nA\n\n\n\n\n");
    keys(&mut a, "u");
    assert_eq!(&*a.doc().text, text);
}

#[test]
fn reopen_saved_blanks_in_middle_and_at_eof() {
    let (_dir, mut a) = setup("A\n\nB");
    keys(&mut a, "iiA");
    wait(&mut a, |_, s| s.contains("VIM INSERT"));
    for _ in 0..4 {
        key(&mut a, Enter, Mods::NONE);
    }
    keys(&mut a, "jkq");
    wait(&mut a, |a, _| !a.editing());
    assert_eq!(&*a.doc().text, "A\n\n\n\n\n\nB");
    keys(&mut a, "iGiXjkq");
    wait(&mut a, |a, _| !a.editing());
    assert_eq!(&*a.doc().text, "A\n\n\n\nX\n\nB");
    keys(&mut a, "GiA");
    key(&mut a, Enter, Mods::NONE);
    keys(&mut a, "jkq");
    wait(&mut a, |a, _| !a.editing());
    assert_eq!(Change::new(a.doc(), 2).source(), "B\n");
    keys(&mut a, "uuu");
    assert_eq!(&*a.doc().text, "A\n\nB");
}

#[test]
fn draft_between_blocks_is_immediately_editable_and_cancel_does_not_write() {
    let (_dir, mut a) = setup("LeftSide\n\nRightSide\n");
    let before = stamp(&a.doc().path);
    keys(&mut a, "i");
    a.prepare_at = Some(Instant::now());
    a.tick();
    keys(&mut a, "o");
    wait(&mut a, |_, s| s.contains("VIM INSERT"));
    let s = screen(&mut a);
    assert_eq!(s.matches("LeftSide").count(), 1);
    assert_eq!(s.matches("RightSide").count(), 1);
    assert_eq!(a.edit_span.as_ref().unwrap().blocks, 1..1);
    keys(&mut a, "   jkq");
    wait(&mut a, |a, _| !a.editing());
    assert_eq!(a.page().reader.cursor(), Some(0));
    keys(&mut a, "jOdiscardjk:q!");
    key(&mut a, Enter, Mods::NONE);
    wait(&mut a, |a, _| !a.editing());
    assert_eq!(a.page().reader.cursor(), Some(1));
    assert_eq!(stamp(&a.doc().path), before);
    keys(&mut a, "Onewjkq");
    wait(&mut a, |a, _| !a.editing());
    assert_eq!(&*a.doc().text, "LeftSide\n\nnew\n\nRightSide\n");
    assert_eq!(a.page().reader.cursor(), Some(1));
    keys(&mut a, "u");
    assert_eq!(&*a.doc().text, "LeftSide\n\nRightSide\n");
    assert_eq!(a.page().reader.cursor(), Some(1));
    keys(&mut a, "r");
    assert_eq!(a.doc().raw(a.page().reader.current()), "new");
}

#[test]
fn draft_write_stays_in_place_then_resplits_and_rebases() {
    let (_dir, mut a) = setup("FirstPart\n\nLastPart");
    keys(&mut a, "io");
    wait(&mut a, |_, s| s.contains("VIM INSERT"));
    a.paste("# NewHead\n\nNewBody".into()).unwrap();
    fs::write(&a.doc().path, "Preface\n\nFirstPart\n\nLastPart").unwrap();
    wait(&mut a, |a, s| {
        a.doc().text.starts_with("Preface") && s.contains("NewBody")
    });
    assert_eq!(a.edit_span.as_ref().unwrap().blocks, 2..2);
    key(&mut a, Esc, Mods::NONE);
    keys(&mut a, ":w");
    key(&mut a, Enter, Mods::NONE);
    wait(&mut a, |a, _| a.doc().blocks.len() == 5);
    assert_eq!(a.edit_span.as_ref().unwrap().blocks, 2..4);
    let s = screen(&mut a);
    for label in ["FirstPart", "NewHead", "NewBody", "LastPart"] {
        assert_eq!(s.matches(label).count(), 1, "{s}");
    }
    keys(&mut a, "GAEndjkq");
    wait(&mut a, |a, _| !a.editing());
    assert_eq!(
        &*a.doc().text,
        "Preface\n\nFirstPart\n\n# NewHead\n\nNewBodyEnd\n\nLastPart"
    );
    assert_eq!(a.doc().heads[0].block, 2);
    assert_eq!(a.page().reader.cursor(), Some(2));
    keys(&mut a, "uu");
    assert_eq!(&*a.doc().text, "Preface\n\nFirstPart\n\nLastPart");
}

#[test]
fn writing_a_merged_list_keeps_both_sides_visible() {
    let (_dir, mut a) = setup("- Original\n\nAfterList");
    keys(&mut a, "io- Addedjk:w");
    key(&mut a, Enter, Mods::NONE);
    wait(&mut a, |a, _| a.doc().text.contains("Added"));
    assert_eq!(a.doc().blocks.len(), 2);
    for name in ["Original", "Added", "AfterList"] {
        assert_eq!(screen(&mut a).matches(name).count(), 1, "{name}");
    }
    keys(&mut a, "q");
    wait(&mut a, |a, _| !a.editing());
    keys(&mut a, "O- Frontjk:w");
    key(&mut a, Enter, Mods::NONE);
    wait(&mut a, |a, _| a.doc().text.contains("Front"));
    for name in ["Front", "Original", "Added", "AfterList"] {
        assert_eq!(screen(&mut a).matches(name).count(), 1, "{name}");
    }
    keys(&mut a, "q");
    wait(&mut a, |a, _| !a.editing());
    assert_eq!(
        a.doc().raw(a.page().reader.current()),
        "- Front\n\n- Original\n\n- Added"
    );
}

#[test]
fn bottom_draft_always_has_room_and_new_list_item_can_merge() {
    let (_dir, mut a) = setup(&format!("{}- First\n", "Para\n\n".repeat(32)));
    keys(&mut a, "iGo");
    wait(&mut a, |_, s| s.contains("VIM INSERT"));
    for height in [8, 9, 10, 20, 28] {
        draw(&mut a, 90, height);
        let page = a.page();
        assert!(page.edit_rect.bottom() <= page.rect.bottom());
        assert_eq!(page.edit_rect.height, 7.min(page.rect.height));
        assert_eq!(page.reader.cursor(), Some(32));
    }
    keys(&mut a, "- Secondjkq");
    wait(&mut a, |a, _| !a.editing());
    assert_eq!(a.page().reader.cursor(), Some(32));
    assert_eq!(a.doc().raw(32), "- First\n\n- Second");
    keys(&mut a, "u");
    assert_eq!(a.doc().raw(32), "- First");
}
