use std::{
    env,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Copy)]
pub enum Action {
    Editor,
    Files,
    Buffers,
    Text,
}
pub mod picker;

pub fn run(
    action: Action,
    root: &Path,
    file: &Path,
    buffers: &[PathBuf],
) -> io::Result<Option<(PathBuf, usize)>> {
    if matches!(action, Action::Editor) {
        let status = if let Some(editor) = env::var_os("EDITOR").filter(|s| !s.is_empty()) {
            let parts = shell_words::split(&editor.to_string_lossy()).map_err(io::Error::other)?;
            let (command, args) = parts
                .split_first()
                .ok_or_else(|| io::Error::other("Empty EDITOR"))?;
            Command::new(command).args(args).arg(file).status()?
        } else {
            match Command::new("nvim").arg(file).status() {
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
    picker::run(action, root, file, buffers)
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
