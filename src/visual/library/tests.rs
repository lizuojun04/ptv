use super::*;
use std::{cell::RefCell, process::Command};
#[test]
fn posters_svg_and_typeset_content_report_exact_size_before_completion() {
    let dir = tempfile::tempdir().unwrap();
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="8">
            <circle cx="4" cy="4" r="4"/></svg>"#;
    fs::write(dir.path().join("sample.svg"), svg).unwrap();
    assert!(
        Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=s=320x120:d=0.2",
                "-c:v",
                "mpeg4"
            ])
            .arg(dir.path().join("video.mp4"))
            .status()
            .unwrap()
            .success()
    );
    for raw in [
        "![](video.mp4)",
        "![](sample.svg)",
        "$x^2$",
        r"$$\frac{a}{b}$$",
        "~~~mermaid\nflowchart LR\nA --> B\n~~~",
    ] {
        let mut doc = Renderer::new(Mode::Kitty).render(raw, 90, "");
        let req = doc.media()[0].request();
        let measurements = RefCell::new(Vec::new());
        let (ready, _) = input::load(&req, dir.path(), None, |update| {
            measurements.borrow_mut().push(update)
        })
        .unwrap();
        let sizes = measurements.into_inner();
        assert!(!sizes.is_empty(), "{raw}");
        doc.apply(sizes);
        let rows = doc.media()[0].lines_in_row();
        doc.apply([ready]);
        let d = &doc.media()[0];
        assert!(d.viewer().is_some(), "{raw}");
        assert_eq!(d.lines_in_row(), rows, "{raw}");
        if req.motion() == Some(Motion::Video) {
            assert_eq!(d.viewer().unwrap().dimensions(), (320, 120));
            assert!(d.duration_ms().is_some());
        }
    }
}

#[test]
fn measurements_outlive_textures_but_not_replaced_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.png");
    let mut lib = Library::new(Mode::Kitty);
    let raw = "![](test.png)";
    image::RgbImage::new(126, 34).save(&path).unwrap();
    let first = lib.open(raw, 80, dir.path());
    let height = first.borrow().height();
    drop(first);
    lib.cache.clear();
    let version = doc::stamp(&path).unwrap();
    assert_eq!(lib.sizes.peek(&version), Some(&(126, 34)));
    let restored = lib.open(raw, 80, dir.path());
    assert_eq!(restored.borrow().height(), height);
    image::RgbImage::new(52, 240).save(&path).unwrap();
    let replacement = lib.open(raw, 80, dir.path());
    assert!(!Rc::ptr_eq(&restored, &replacement));
    assert!(replacement.borrow().height() > height);
}

#[test]
fn reflow_preserves_the_request_and_respects_other_splits() {
    let dir = Path::new("/tmp");
    let raw = "$$x=2$$";
    let mut lib = Library::new(Mode::Kitty);
    let mut a = lib.open(raw, 80, dir);
    let b = lib.open(raw, 80, dir);
    assert!(Rc::ptr_eq(&a, &b));
    let id = |block: &Block| block.borrow().document.as_ref().unwrap().media()[0].id();
    lib.reflow(&mut a, 50, dir);
    assert_ne!(id(&a), id(&b));
    assert_eq!(b.borrow().document.as_ref().unwrap().width(), 80);
    let new_id = id(&a);
    lib.reflow(&mut a, 40, dir);
    assert_eq!(id(&a), new_id);
    assert_eq!(id(&lib.open(raw, 40, dir)), new_id);
    lib.reflow(&mut a, 80, dir);
    assert!(Rc::ptr_eq(&a, &b));
}

#[test]
fn long_table_requests_only_visible_rows_and_deduplicates_occurrences() {
    let mut lib = Library::new(Mode::Kitty);
    let dir = Path::new("/tmp");
    let mut raw = String::from("|A|B|\n|-|-|\n");
    for i in 0..100 {
        raw.push_str(&format!("|![](img{i}.png)|![](img{i}.png)|\n"));
    }
    let view = lib.open(&raw, 100, dir);
    let range = |i: usize| {
        view.borrow().document.as_ref().unwrap().media()[i]
            .lines_in_row()
            .unwrap()
    };
    lib.fill(&view, dir, range(0));
    assert_eq!(lib.pending.len(), 1);
    lib.fill(&view, dir, range(1));
    assert_eq!(lib.pending.len(), 1);
    lib.fill(&view, dir, range(198));
    assert_eq!(lib.pending.len(), 2);
}

#[test]
fn relative_paths_are_scoped_to_the_markdown_directory() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let mut lib = Library::new(Mode::Blocks);
    let raw = "![](item.png)";
    let left = lib.open(raw, 80, a.path());
    let right = lib.open(raw, 80, b.path());
    assert!(!Rc::ptr_eq(&left, &right));
    assert_eq!(
        left.borrow().assets().next(),
        Some(&a.path().join("item.png"))
    );
    assert_eq!(
        right.borrow().assets().next(),
        Some(&b.path().join("item.png"))
    );
}

#[test]
fn resizing_a_split_can_evict_its_previous_layout() {
    let dir = Path::new("/tmp");
    let mut lib = Library::new(Mode::Kitty);
    let mut left = lib.open("$$x$$", 80, dir);
    let right = left.clone();
    for i in 1..256 {
        lib.open(&format!("$$x_{i}$$"), 80, dir);
    }
    assert_eq!(lib.cache.len(), 256);
    lib.reflow(&mut left, 44, dir);
    assert_eq!(left.borrow().document.as_ref().unwrap().width(), 44);
    assert_eq!(right.borrow().document.as_ref().unwrap().width(), 80);
    assert!(right.borrow().cached.is_none());
}
