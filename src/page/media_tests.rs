use super::*;
use crate::graphics::Mode;
use ratatui::{Terminal, backend::TestBackend};
use std::{
    fs,
    io::{Cursor, Read, Write},
    net::TcpListener,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

fn document(root: &Path, body: &str) -> Doc {
    let path = root.join("preview.md");
    fs::write(&path, body).unwrap();
    Doc::load(path).unwrap()
}

fn paint(page: &mut Page, doc: &Doc, lib: &mut Library) -> (Vec<String>, Vec<Rect>) {
    let mut terminal = Terminal::new(TestBackend::new(page.rect.width, page.rect.height)).unwrap();
    let mut images = vec![];
    terminal
        .draw(|frame| page.draw(frame, doc, lib, &mut images, &mut vec![], None))
        .unwrap();
    let text = terminal
        .backend()
        .buffer()
        .content
        .chunks(page.rect.width as usize)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect())
        .collect();
    (text, images.iter().map(|image| image.area).collect())
}

fn settle(lib: &mut Library) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while lib.busy() {
        assert!(Instant::now() < deadline);
        lib.poll();
        thread::sleep(Duration::from_millis(2));
    }
}

fn line(lines: &[String], text: &str) -> usize {
    lines
        .iter()
        .position(|l| l.contains(text))
        .unwrap_or_else(|| panic!("missing {text} in {lines:#?}"))
}

#[test]
fn files_reserve_the_final_frame_and_table_on_the_first_draw() {
    let dir = tempfile::tempdir().unwrap();
    for (name, w, h) in [
        ("wide.png", 460, 48),
        ("tall.jpg", 32, 180),
        ("test.gif", 124, 62),
    ] {
        image::RgbImage::new(w, h)
            .save(dir.path().join(name))
            .unwrap();
    }
    let doc = document(
        dir.path(),
        "![](wide.png)\n\nCaption\n\n|A|B|C|\n|---|---|---|\n|![](test.gif)|![](tall.jpg)|![](wide.png)|\n|End|2|3|",
    );
    for mode in [Mode::Kitty, Mode::Tmux, Mode::Blocks] {
        for width in [48, 120] {
            let mut lib = Library::new(mode);
            let mut page = Page::new(0);
            page.rect = Rect::new(0, 0, width, 52);
            let (before, empty) = paint(&mut page, &doc, &mut lib);
            assert!(empty.is_empty());
            assert!(before.iter().any(|l| l.contains("Loading")));
            settle(&mut lib);
            let (after, images) = paint(&mut page, &doc, &mut lib);
            assert_eq!(line(&before, "Caption"), line(&after, "Caption"));
            assert_eq!(line(&before, "End"), line(&after, "End"));
            assert_eq!(before[line(&before, "End")], after[line(&after, "End")]);
            assert!(!after.iter().any(|l| l.contains("Loading")));
            if mode != Mode::Blocks {
                assert_eq!(images.len(), 4);
                assert!(images[0].height < 6);
            } else {
                assert!(after.iter().any(|l| l.contains('▀')));
            }
        }
    }
}

// The HTTP server only responds after the test scrolls. No external network.
fn delayed_picture(w: u32, h: u32) -> (String, mpsc::Sender<()>) {
    let mut image = Cursor::new(Vec::new());
    image::RgbImage::new(w, h)
        .write_to(&mut image, image::ImageFormat::Png)
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/test.png", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        if rx.recv_timeout(Duration::from_secs(5)).is_err() {
            return;
        }
        let (mut conn, _) = listener.accept().unwrap();
        let mut buf = [0; 2048];
        let _ = conn.read(&mut buf).unwrap();
        let data = image.into_inner();
        write!(conn,"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",data.len()).unwrap();
        conn.write_all(&data).unwrap();
    });
    (url, tx)
}

#[test]
fn delayed_table_cells_preserve_the_same_reading_line_in_each_split() {
    let dir = tempfile::tempdir().unwrap();
    let (wide, a) = delayed_picture(600, 40);
    let (small, b) = delayed_picture(50, 20);
    let text = "A long paragraph that reflows in a narrow column. ".repeat(2);
    let doc = document(
        dir.path(),
        &format!("|A|B|\n|---|---|\n|![]({wide})|![]({small})|\n|{text}|x|\n|ReadHere|2|\n|End|3|"),
    );
    let mut lib = Library::new(Mode::Kitty);
    let mut left = Page::new(0);
    left.rect = Rect::new(0, 0, 108, 36);
    let mut right = left.duplicate();
    right.rect = Rect::new(0, 0, 52, 36);
    for page in [&mut left, &mut right] {
        let (first, _) = paint(page, &doc, &mut lib);
        let row = line(&first, "ReadHere");
        page.viewport(&doc, &mut lib).scroll(row as isize);
        assert_eq!(line(&paint(page, &doc, &mut lib).0, "ReadHere"), 0);
    }
    let old = left.reader.top.row;
    a.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !lib.poll() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(2));
    }
    for page in [&mut left, &mut right] {
        assert_eq!(line(&paint(page, &doc, &mut lib).0, "ReadHere"), 0);
    }
    b.send(()).unwrap();
    settle(&mut lib);
    for page in [&mut left, &mut right] {
        assert_eq!(line(&paint(page, &doc, &mut lib).0, "ReadHere"), 0);
        page.reader.jump(0);
        let (ready, images) = paint(page, &doc, &mut lib);
        assert_eq!(images.len(), 2);
        assert!(line(&ready, "ReadHere") < old);
    }
}

#[test]
fn scrolling_into_an_estimate_keeps_the_caption_on_screen() {
    let dir = tempfile::tempdir().unwrap();
    let (url, go) = delayed_picture(640, 64);
    let doc = document(dir.path(), &format!("Earlier\n\n![]({url})\n\nCaption"));
    let mut lib = Library::new(Mode::Kitty);
    let mut page = Page::new(0);
    page.rect = Rect::new(0, 0, 110, 36);
    page.reader.jump(1);
    let (first, _) = paint(&mut page, &doc, &mut lib);
    let top = line(&first, "Caption") - 4;
    page.viewport(&doc, &mut lib).scroll(top as isize);
    let (before, _) = paint(&mut page, &doc, &mut lib);
    assert_eq!(line(&before, "Caption"), 4);
    go.send(()).unwrap();
    settle(&mut lib);
    let (after, images) = paint(&mut page, &doc, &mut lib);
    assert_eq!(line(&after, "Caption"), 4);
    assert_eq!(images.len(), 1);
}

#[test]
fn visual_selection_retains_context_when_a_picture_shrinks() {
    let dir = tempfile::tempdir().unwrap();
    let (url, go) = delayed_picture(640, 10);
    let doc = document(
        dir.path(),
        &format!(
            "{}![]({url})\n\nCaption\n\n{}",
            "above\n\n".repeat(20),
            "below\n\n".repeat(20)
        ),
    );
    let mut lib = Library::new(Mode::Kitty);
    let mut page = Page::new(0);
    page.rect = Rect::new(0, 0, 110, 36);
    page.reader.jump(20);
    page.reader.select_to(20);
    page.reader.start_visual();
    page.reader.select_to(21);
    let (before, _) = paint(&mut page, &doc, &mut lib);
    assert!(line(&before, "Caption") > 7);
    go.send(()).unwrap();
    settle(&mut lib);
    let (after, _) = paint(&mut page, &doc, &mut lib);
    assert_eq!(line(&after, "Caption"), 7);
    assert_eq!(page.reader.selected(), 20..22);
}

#[test]
fn scroll_back_and_resize_reuse_ready_rasters_without_another_decode() {
    let dir = tempfile::tempdir().unwrap();
    image::RgbImage::new(135, 72)
        .save(dir.path().join("tile.png"))
        .unwrap();
    let doc = document(
        dir.path(),
        &format!("![](tile.png)\n\n{}", "body\n\n".repeat(70)),
    );
    let mut page = Page::new(0);
    let mut lib = Library::new(Mode::Kitty);
    page.rect = Rect::new(0, 0, 92, 20);
    paint(&mut page, &doc, &mut lib);
    settle(&mut lib);
    let id = |p: &Page| {
        p.cache
            .peek(&0)
            .unwrap()
            .borrow()
            .document
            .as_ref()
            .unwrap()
            .media()[0]
            .id()
    };
    let original = id(&page);
    page.reader.jump(50);
    paint(&mut page, &doc, &mut lib);
    assert!(page.cache.peek(&0).is_none());
    page.reader.jump(0);
    for width in [92, 43, 100] {
        page.rect.width = width;
        let (_, images) = paint(&mut page, &doc, &mut lib);
        assert_eq!(images.len(), 1);
        assert_eq!(id(&page), original);
        assert!(!lib.busy());
    }
}

#[test]
fn footer_tracks_the_first_visible_failure_in_a_long_table() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("bad.png"), b"bad").unwrap();
    let doc = document(
        dir.path(),
        "| Media |\n|---|\n| ![](missing.png) |\n| ![](bad.png) |\n| End |",
    );
    let mut lib = Library::new(Mode::Blocks);
    let mut page = Page::new(0);
    page.rect = Rect::new(0, 0, 90, 60);
    paint(&mut page, &doc, &mut lib);
    settle(&mut lib);
    let (lines, _) = paint(&mut page, &doc, &mut lib);
    assert_eq!(page.media_error, Some("[Image not found]"));
    page.rect.height = 2;
    page.reader.top.row = line(&lines, "[Image decode failed]");
    paint(&mut page, &doc, &mut lib);
    assert_eq!(page.media_error, Some("[Image decode failed]"));
    page.reader.top.row = line(&lines, "End");
    paint(&mut page, &doc, &mut lib);
    assert!(page.media_error.is_none());
}
