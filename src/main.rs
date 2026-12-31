mod app;
mod clipboard;
mod display;
mod doc;
mod editor;
mod external;
mod find;
mod host;
mod workspace;
use pt_render::{graphics, layout as rich};
mod layout;
mod page;
mod palette;
mod progress;
mod search;
mod tree;
mod visual;
mod watch;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub fn clip(text: String, width: u16, tail: bool) -> String {
    let w = usize::from(width);
    if text.width() <= w {
        return text;
    }
    let mut left = w.saturating_sub(1);
    let mut fit = |g: &&str| {
        if let Some(n) = left.checked_sub(g.width()) {
            left = n;
            true
        } else {
            false
        }
    };
    if tail {
        let mut parts = text
            .graphemes(true)
            .rev()
            .take_while(&mut fit)
            .collect::<Vec<_>>();
        parts.reverse();
        format!("…{}", parts.concat())
    } else {
        format!(
            "{}…",
            text.graphemes(true).take_while(fit).collect::<String>()
        )
    }
}

use crossterm::{
    cursor::{SetCursorStyle, Show},
    event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyEventKind},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::{
    env, fs,
    io::{self, BufWriter, IsTerminal, stdout},
    path::PathBuf,
};
fn start() -> io::Result<()> {
    enable_raw_mode()?;
    execute!(
        stdout(),
        EnterAlternateScreen,
        EnableBracketedPaste,
        event::EnableFocusChange
    )
}
struct Screen;
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(
            stdout(),
            DisableBracketedPaste,
            event::DisableFocusChange,
            SetCursorStyle::DefaultUserShape,
            Show,
            LeaveAlternateScreen
        );
        let _ = disable_raw_mode();
    }
}
fn run(app: &mut app::App) -> io::Result<()> {
    let _screen = Screen;
    start()?;
    let mut term = Terminal::new(CrosstermBackend::new(BufWriter::with_capacity(
        65536,
        stdout(),
    )))?;
    let mut display = display::Display::default();
    let mut graphics = graphics::Graphics::default();
    let mut dirty = true;
    let mut placements = vec![];
    let mut preview = false;
    let mut warm = None;
    let mut prepare = true;
    while !app.exit {
        dirty |= app.tick();
        if let Some(action) = app.action.take() {
            graphics.clear(term.backend_mut())?;
            drop(Screen);
            let buffers = app
                .docs
                .values()
                .filter(|d| d.stamp.is_some())
                .map(|d| d.path.clone())
                .collect::<Vec<_>>();
            prepare |= matches!(action, external::Action::Editor);
            let file = app.editor_file().to_owned();
            let result = match action {
                external::Action::Editor => app.full_editor(&file, &mut warm).map(|_| None),
                external::Action::RemoteEditor => app.host_edit().map(|_| None),
                external::Action::Merge => app.merge_file().map(|_| None),
                _ => external::picker::run(
                    action,
                    app.root(),
                    if matches!(action, external::Action::Anchors) {
                        &app.doc().path
                    } else {
                        app.editor_file()
                    },
                    buffers.iter().map(PathBuf::as_path),
                    &app.doc().anchors,
                ),
            };
            start()?;
            term.clear()?;
            display = display::Display::default();
            app.refresh();
            if let Err(e) = result.and_then(|res| match res {
                Some(external::Choice::File(p, line)) => app.open(&p, line),
                Some(external::Choice::Anchor(id)) => {
                    if let Some(i) = app.doc().anchors.find(&id) {
                        app.go_anchor(i)
                    } else {
                        app.notice = "Anchor no longer available".into()
                    }
                    Ok(())
                }
                None => Ok(()),
            }) {
                app.notice = e.to_string()
            }
            dirty = true;
        }
        let repaint = std::mem::take(&mut app.grid_dirty);
        if dirty {
            if preview != app.previewing() {
                graphics.hide(term.backend_mut())?;
                preview = !preview
            }
            let viewport = display.draw(&mut term, app, &mut placements)?;
            display.flush(term.backend_mut(), app)?;
            if let Some(viewport) = viewport {
                graphics.sync(term.backend_mut(), viewport, &placements)?;
            }
            dirty = false;
            if prepare && app.editor_file().is_file() {
                warm = external::Warm::start();
                prepare = false;
            }
        } else if repaint && app.editing() {
            display.update_editor(&mut term, app)?;
            display.flush(term.backend_mut(), app)?;
        }
        if app.wait_input()? {
            let input = event::read()?;
            let forwarded = app.editing() && matches!(input, Event::Key(_) | Event::Paste(_));
            let result = match input {
                Event::Key(k) if k.kind != KeyEventKind::Release => app.key(k),
                Event::Paste(s) => app.paste(s),
                Event::FocusGained => {
                    app.refresh();
                    Ok(())
                }
                Event::Resize(..) => {
                    app.resize_cells();
                    Ok(())
                }
                _ => continue,
            };
            dirty = !forwarded || result.is_err();
            if let Err(e) = result {
                app.notice = e.to_string()
            }
        }
    }
    graphics.clear(term.backend_mut())?;
    let sync = app.finish_sync();
    app.save_window()?;
    sync
}
fn launch() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let mut theme = env::var("PTV_THEME").unwrap_or_else(|_| "tide".into());
    let mut files = vec![];
    let mut root = env::current_dir()?;
    let mut flags = true;
    let mut remote: Option<(String, Vec<String>)> = None;
    let mut force = false;
    let mut attach = None;
    let mut local = false;
    let mut mode = None;
    while let Some(arg) = args.next() {
        match arg.to_str().filter(|_| flags) {
            Some(
                kind @ ("--clipboard-text"
                | "--clipboard-original"
                | "--clipboard-image"
                | "--clipboard-file"
                | "--clipboard-video"),
            ) => {
                let result = clipboard::serve(kind, args.next().map(PathBuf::from));
                if let Err(e) = &result {
                    println!("{e}");
                }
                return result;
            }
            Some(
                cmd @ ("serve" | "--daemon" | "--bridge" | "stop" | "hosts" | "hive" | "windows"
                | "name" | "connect" | "disconnect"),
            ) if !local && remote.is_none() => {
                return host::cli(
                    cmd,
                    args.map(|a| a.to_string_lossy().into_owned()).collect(),
                );
            }
            Some("new") if !local && remote.is_none() => force = true,
            Some("attach") if !local && remote.is_none() => {
                attach = Some(
                    args.next()
                        .ok_or_else(|| io::Error::other("Expected [host:]number"))?
                        .to_string_lossy()
                        .into_owned(),
                )
            }
            Some("--picker-preview") => return external::picker::preview(args),
            Some("--picker-grep") => return external::picker::grep(args.next()),
            Some("--help" | "-h") => {
                println!(
                    "ptv [--theme tide|terminal|night|plain] [--blocks] [DIRECTORY] [FILE ...]\nptv [user@]HOST:PATH [HOST:PATH ...]\nptv new [HOST:]PATH    ptv attach [HOST:]NUMBER\nptv hosts | hive | windows [HOST] | name NAME | connect ALIAS | disconnect ALIAS | serve | stop\n\nSpace h  hosts    Space e  files    Space o  outline    i  select/edit block    ?  keys    q  quit"
                );
                return Ok(());
            }
            Some("--version" | "-V") => {
                println!("ptv {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--blocks") => mode = Some(graphics::Mode::Blocks),
            Some("--theme") => {
                theme = args
                    .next()
                    .ok_or_else(|| io::Error::other("Missing theme"))?
                    .to_string_lossy()
                    .into()
            }
            Some("--") => flags = false,
            _ => {
                if let Some((host, path)) = arg.to_str().and_then(workspace::target)
                    && !std::path::Path::new(&arg).exists()
                {
                    let (name, items) = remote.get_or_insert_with(|| (host.into(), vec![]));
                    if local || name != host {
                        return Err(io::Error::other("Use one SSH workspace per ptv process"));
                    }
                    items.push(path.into());
                    continue;
                }
                if remote.is_some() {
                    return Err(io::Error::other("Use HOST:PATH for each remote file"));
                }
                local = true;
                let path = fs::canonicalize(&arg)
                    .map_err(|e| io::Error::other(format!("{} · {e}", arg.to_string_lossy())))?;
                if path.is_dir() {
                    root = path
                } else {
                    files.push(path)
                }
            }
        }
    }
    if !stdout().is_terminal() {
        return Err(io::Error::other("Open ptv in a terminal"));
    }
    if let Some(path) = files.first()
        && !path.starts_with(&root)
    {
        root = path.parent().unwrap().to_path_buf()
    }
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")));
    let manifests = if let Some(path) = config.map(|p| p.join("ptv/plugins.json"))
        && path.exists()
    {
        serde_json::from_slice(&fs::read(path)?)?
    } else {
        serde_json::Value::Null
    };
    let mode = mode.unwrap_or_else(graphics::Mode::detect);
    crossterm::style::force_color_output(mode != graphics::Mode::Mono);
    let config = app::windows::Config {
        mode,
        theme,
        manifests,
    };
    let catalog = host::list()?;
    let local_node = catalog.node(&catalog.local)?;
    let (node, op) = if let Some(spec) = attach {
        let (name, n) = spec.rsplit_once(':').unwrap_or(("", spec.as_str()));
        let n = n
            .parse()
            .map_err(|_| io::Error::other("Expected [host:]number"))?;
        let node = catalog.find(name)?;
        (host::ready(node)?, host::Op::Read(n))
    } else if let Some((alias, args)) = remote {
        eprintln!("Connecting to {alias}…");
        (host::connect(&alias, None)?, host::Op::Open(args, force))
    } else {
        if !local
            && !force
            && let Some((id, n)) = &catalog.last
            && let Ok(node) = catalog.node(id)
        {
            let saved = host::ready(node)
                .and_then(|node| app::App::launch(config.clone(), &node, host::Op::Read(*n)));
            match saved {
                Ok(mut app) => return run(&mut app),
                Err(e) => eprintln!("Could not restore {}:{n} · {e}", node.name),
            }
        }
        let paths = std::iter::once(root)
            .chain(files)
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        (local_node.clone(), host::Op::Open(paths, force))
    };
    let mut app = app::App::launch(config, &node, op)?;
    run(&mut app)
}
fn main() {
    if let Err(e) = launch() {
        eprintln!("ptv · {e}");
        std::process::exit(1)
    }
}
