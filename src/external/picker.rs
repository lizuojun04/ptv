use super::{Action, Choice};
use crate::workspace::{
    Request, mount,
    picker::{self as bridge, Query},
};
use crate::{rich, tree};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use pt_render::navigation::{Catalog, Kind};
use ratatui::style::Color;
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const COLORS: &str = "--color=hl:#2eb3df,hl+:#10dfca,fg:#c0caf5,fg+:#c0caf5,pointer:#49dcf2,marker:#1fc7ab,info:#3c9892,spinner:#30ed43,header:#089660,prompt:#7dcfff";

fn prompt(root: &Path, action: Action) -> String {
    if let Some(m) = mount(root) {
        return format!(
            "{}:{}/",
            m.name.lock().unwrap(),
            rich::clean(&m.remote(root).to_string_lossy()).trim_end_matches('/')
        );
    }
    let home = env::var_os("HOME");
    let path = home
        .and_then(|h| root.strip_prefix(h).ok())
        .map(|p| Path::new("~").join(p))
        .unwrap_or_else(|| root.into());
    let name = match action {
        Action::Buffers => "Buffers  ",
        Action::Text => "Grep  ",
        Action::Anchors => "Anchors  ",
        _ => "",
    };
    let display = rich::clean(&path.to_string_lossy()).replace('\n', "⏎");
    format!("{name}{}/", display.trim_end_matches('/'))
}

// Only the last field is displayed. Keep the original bytes out of both the
// shell and ANSI parsing, even for filenames containing tabs or newlines.
fn row(out: &mut impl Write, path: &Path, line: usize, prefix: &str, tail: &str) -> io::Result<()> {
    let (icon, Color::Rgb(r, g, b)) = tree::icon(&tree::name(path)) else {
        unreachable!()
    };
    let label = rich::clean(&path.to_string_lossy()).replace('\n', "⏎");
    write!(
        out,
        "{}\t{line}\t{prefix}\x1b[38;2;{r};{g};{b}m{icon}\x1b[0m {label}{tail}\0",
        B64.encode(path.as_os_str().as_bytes())
    )
}

fn decode(encoded: &[u8]) -> io::Result<PathBuf> {
    Ok(OsString::from_vec(B64.decode(encoded).map_err(io::Error::other)?).into())
}

fn rg(root: &Path, query: Option<&OsStr>, out: &mut impl Write) -> io::Result<()> {
    crate::search::rg(root, query, |r| {
        read_rows(&mut BufReader::new(r), query.is_some(), out)
    })
}

pub(crate) fn read_rows(
    input: &mut impl BufRead,
    matches: bool,
    out: &mut impl Write,
) -> io::Result<()> {
    let mut path = vec![];
    let mut text = vec![];
    loop {
        path.clear();
        if input.read_until(0, &mut path)? == 0 {
            return out.flush();
        }
        path.pop();
        let file = Path::new(OsStr::from_bytes(&path));
        let file = file.strip_prefix(".").unwrap_or(file);
        if matches {
            text.clear();
            input.read_until(b'\n', &mut text)?;
            let data = String::from_utf8_lossy(&text);
            let mut fields = data.trim_end().splitn(3, ':');
            let Some(line) = fields.next().and_then(|n| n.parse::<usize>().ok()) else {
                continue;
            };
            let col = fields.next().unwrap_or("");
            let content = rich::clean(fields.next().unwrap_or(""));
            row(
                out,
                file,
                line,
                "",
                &format!("\x1b[36m:{line}:{col}:\x1b[0m {content}"),
            )?;
        } else {
            row(out, file, 0, "", "")?;
        }
    }
}

pub fn grep(query: Option<OsString>) -> io::Result<()> {
    if let Some(q) = query.filter(|s| !s.is_empty()) {
        if bridge::run(Query::Grep(q.to_string_lossy().into_owned()))? {
            return Ok(());
        }
        rg(
            Path::new("."),
            Some(&q),
            &mut BufWriter::new(io::stdout().lock()),
        )?;
    }
    Ok(())
}

pub fn preview(mut args: impl Iterator<Item = OsString>) -> io::Result<()> {
    let path = decode(args.next().unwrap_or_default().as_bytes())?;
    let line = args
        .next()
        .and_then(|s| s.to_str()?.parse::<usize>().ok())
        .unwrap_or(0);
    if bridge::run(Query::Preview(
        path.clone(),
        line,
        env::var("FZF_PREVIEW_LINES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(24),
    ))? {
        return Ok(());
    }
    for name in ["bat", "batcat"] {
        let mut cmd = Command::new(name);
        cmd.args([
            "--color=always",
            "--style=numbers,changes",
            "--paging=never",
            "--wrap=never",
        ]);
        if line > 0 {
            cmd.arg("--highlight-line").arg(line.to_string());
        }
        let error = cmd.arg("--").arg(&path).exec();
        if error.kind() != io::ErrorKind::NotFound {
            return Err(error);
        }
    }
    let input = BufReader::new(File::open(path)?);
    let mut out = BufWriter::new(io::stdout().lock());
    for (i, bytes) in input.split(b'\n').enumerate() {
        let bytes = bytes?;
        if bytes.contains(&0) {
            writeln!(out, "Binary file")?;
            break;
        }
        let color = if line == i + 1 { "36" } else { "90" };
        writeln!(
            out,
            "\x1b[{color}m{:>5} \x1b[0m{}",
            i + 1,
            rich::clean(&String::from_utf8_lossy(&bytes))
        )?;
    }
    out.flush()
}

pub fn run<'a>(
    action: Action,
    root: &Path,
    file: &Path,
    buffers: impl Iterator<Item = &'a Path>,
    anchors: &Catalog,
) -> io::Result<Option<Choice>> {
    let remote = mount(root);
    let mut fzf = Command::new("fzf");
    fzf.current_dir(root)
        .env("PTV_EXE", env::current_exe()?)
        .args([
            "--layout=reverse",
            "--ansi",
            "--no-multi",
            "--border=none",
            "--read0",
            "--print0",
            "--pointer=▌",
            "--delimiter=\t",
            if matches!(action, Action::Anchors) {
                "--with-nth=4.."
            } else {
                "--with-nth=3.."
            },
            "--preview",
            r#"exec "$PTV_EXE" --picker-preview {1} {2}"#,
            &format!(
                "--preview-window={}{}",
                if crossterm::terminal::size().is_ok_and(|(w, _)| w < 94) {
                    "down,52%,border-top"
                } else {
                    "right,59%,border-left"
                },
                if remote.is_some() { "" } else { ",+{2}-/2" }
            ),
            "--prompt",
            &prompt(root, action),
        ])
        .stdout(Stdio::piped())
        .stdin(Stdio::piped());
    if env::var_os("FZF_DEFAULT_OPTS").is_none() && env::var_os("FZF_DEFAULT_OPTS_FILE").is_none() {
        fzf.arg(COLORS);
    }
    // Ubuntu 22.04 ships fzf 0.29 with only the default and inline info layouts.
    static HELP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let opts = HELP.get_or_init(|| {
        Command::new("fzf")
            .arg("--help")
            .output()
            .map(|help| String::from_utf8_lossy(&help.stdout).into_owned())
            .unwrap_or_default()
    });
    if opts.contains("inline[-right]") || opts.contains("inline-right") {
        fzf.arg("--info=inline-right");
    }
    if opts.contains("--highlight-line") {
        fzf.arg("--highlight-line");
    }
    if opts.contains("--preview-border") {
        fzf.arg("--color=preview-border:#249bb0");
    }
    if matches!(action, Action::Text) {
        fzf.args([
            "--disabled",
            "--bind",
            r#"change:reload:sleep 0.05; exec "$PTV_EXE" --picker-grep {q}"#,
        ]);
    }
    let _bridge = remote
        .as_ref()
        .map(|m| bridge::attach(m.clone(), root, &mut fzf))
        .transpose()?;
    let mut picker = fzf.spawn()?;
    let mut input = BufWriter::new(picker.stdin.take().unwrap());
    let result = match action {
        Action::Files if remote.is_some() => {
            let m = remote.unwrap();
            let rx = m.link.submit(Request::Search(m.remote(root), None));
            // Esc should still work while the host is scanning a large tree.
            loop {
                match rx.recv_timeout(std::time::Duration::from_millis(30)) {
                    Ok(reply) => break bridge::rows(reply, false, &mut input),
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        break Err(io::Error::other(" Offline"));
                    }
                    Err(_) if picker.try_wait()?.is_some() => return Ok(None),
                    Err(_) => (),
                }
            }
        }
        Action::Files => rg(root, None, &mut input),
        Action::Buffers => buffers
            .enumerate()
            .try_for_each(|(i, p)| {
                let marker = if p == file { "%" } else { " " };
                row(
                    &mut input,
                    p.strip_prefix(root)
                        .unwrap_or(&crate::workspace::display(p)),
                    0,
                    &format!("{:>3} {marker}  ", i + 1),
                    "",
                )
            })
            .and_then(|()| input.flush()),
        Action::Anchors => {
            let path = B64.encode(crate::workspace::display(file).as_os_str().as_bytes());
            anchors
                .entries()
                .iter()
                .enumerate()
                .try_for_each(|(index, h)| {
                    let kind = match h.kind {
                        Kind::Heading(d) => format!("H{d}"),
                        Kind::Html => "HTML".into(),
                        Kind::Definition => "NOTE".into(),
                        Kind::Reference => "REF".into(),
                    };
                    let label = rich::clean(&format!("{}  #{}", h.title, h.id)).replace('\n', " ");
                    write!(
                        input,
                        "{path}\t{}\t{index}\t\x1b[90m{:>5}  \x1b[36m{kind:<5}\x1b[0m {label}\0",
                        h.line, h.line
                    )
                })
                .and_then(|()| input.flush())
        }
        Action::Text => Ok(()),
        Action::Editor | Action::RemoteEditor | Action::Merge => unreachable!(),
    };
    drop(input);
    if let Err(e) = result
        && e.kind() != io::ErrorKind::BrokenPipe
    {
        let _ = picker.kill();
        let _ = picker.wait();
        return Err(e);
    }
    let out = picker.wait_with_output()?;
    if matches!(out.status.code(), Some(1 | 130)) {
        return Ok(None);
    }
    if !out.status.success() {
        return Err(io::Error::other(format!("fzf exited with {}", out.status)));
    }
    if out.stdout.is_empty() {
        return Ok(None);
    }
    let mut fields = out.stdout.splitn(4, |b| *b == b'\t');
    let file = decode(fields.next().unwrap())?;
    let line = fields
        .next()
        .and_then(|s| std::str::from_utf8(s).ok()?.parse().ok())
        .ok_or_else(|| io::Error::other("Invalid fzf result"))?;
    if matches!(action, Action::Anchors) {
        let entry = fields
            .next()
            .and_then(|s| std::str::from_utf8(s).ok()?.parse::<usize>().ok())
            .and_then(|i| anchors.entries().get(i))
            .ok_or_else(|| io::Error::other("Invalid anchor"))?;
        return Ok(Some(Choice::Anchor(entry.id.clone())));
    }
    let choice = match mount(root) {
        Some(m) => m.resolve(root, &file),
        None => root.join(file),
    };
    Ok(Some(Choice::File(choice, line)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grep_rows_keep_exact_paths_and_line_numbers_separate_from_colored_labels() {
        let mut source = &b"./a b:\tx\n':22:\xff.rs\0\x31\x32:7:x:y\tz\nsecond.md\x001:9:foo\n"[..];
        let mut out = vec![];
        read_rows(&mut source, true, &mut out).unwrap();
        let mut rows = out.split(|b| *b == 0);
        let mut fields = rows.next().unwrap().split(|b| *b == b'\t');
        assert_eq!(
            decode(fields.next().unwrap())
                .unwrap()
                .as_os_str()
                .as_bytes(),
            b"a b:\tx\n':22:\xff.rs"
        );
        assert_eq!(fields.next().unwrap(), b"12");
        let label = std::str::from_utf8(fields.next().unwrap()).unwrap();
        assert!(label.contains("38;2;") && label.contains(":12:7:") && label.contains("x:y    z"));
        assert_eq!(fields.next(), None);
        assert_eq!(
            rows.next().unwrap().split(|b| *b == b'\t').nth(1),
            Some(&b"1"[..])
        );
    }
}
