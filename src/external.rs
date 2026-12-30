use std::{
    env,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
};

#[derive(Clone, Copy)]
pub enum Action {
    Editor,
    Files,
    Buffers,
    Text,
    Anchors,
}
pub enum Choice {
    File(PathBuf, usize),
    Anchor(String),
}
pub mod picker;
mod warm;
pub use warm::Warm;

fn edit(command: &str, args: &[String], file: &Path) -> io::Result<ExitStatus> {
    let mut editor = Command::new(command);
    if Path::new(command)
        .file_name()
        .is_some_and(|name| name == "nvim")
        && !args
            .iter()
            .any(|arg| arg.starts_with("--remote") || arg == "--server")
    {
        // Once the last UI has committed to a normal exit, let the server
        // finish LSP and plugin shutdown without holding the terminal.
        editor.args([
            "--cmd",
            concat!(
                "autocmd VimLeavePre * if exists(':detach') == 2 && !v:dying ",
                "&& v:exiting == 0 && len(nvim_list_uis()) == 1 | detach | endif"
            ),
        ]);
    }
    editor.args(args).arg(file).status()
}

pub fn run<'a>(
    action: Action,
    warm: &mut Option<Warm>,
    root: &Path,
    file: &Path,
    buffers: impl Iterator<Item = &'a Path>,
    anchors: &pt_render::navigation::Catalog,
) -> io::Result<Option<Choice>> {
    if matches!(action, Action::Editor) {
        let status = if let Some(status) = warm.take().and_then(|server| server.attach(file)) {
            status?
        } else if let Some(editor) = env::var_os("EDITOR").filter(|s| !s.is_empty()) {
            let parts = shell_words::split(&editor.to_string_lossy()).map_err(io::Error::other)?;
            let (command, args) = parts
                .split_first()
                .ok_or_else(|| io::Error::other("Empty EDITOR"))?;
            edit(command, args, file)?
        } else {
            match edit("nvim", &[], file) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    Command::new("vim").arg(file).status()?
                }
                other => other?,
            }
        };
        return if status.success() {
            Ok(None)
        } else {
            Err(io::Error::other(format!("Editor exited with {status}")))
        };
    }
    picker::run(action, root, file, buffers, anchors)
}
pub fn yank(text: &str, tmux: bool) -> io::Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut out = io::stdout().lock();
    if tmux {
        write!(out, "\x1bPtmux;\x1b")?
    }
    write!(out, "\x1b]52;c;{}\x07", STANDARD.encode(text))?;
    if tmux {
        write!(out, "\x1b\\")?
    }
    out.flush()
}
