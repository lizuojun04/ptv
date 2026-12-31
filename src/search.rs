use std::{
    ffi::OsStr,
    io::{self, Read},
    path::Path,
    process::{Command, Stdio},
};

pub fn rg(
    root: &Path,
    query: Option<&OsStr>,
    consume: impl FnOnce(&mut dyn Read) -> io::Result<()>,
) -> io::Result<()> {
    let mut cmd = Command::new("rg");
    cmd.current_dir(root)
        .args(["--hidden", "--null", "--color=never", "--no-config"]);
    for pattern in [
        "!.git",
        "!.jj",
        "!.venv",
        "!node_modules",
        "!target",
        "!.cache",
        "!__pycache__",
    ] {
        cmd.args(["-g", pattern]);
    }
    if let Some(q) = query {
        cmd.args([
            "--smart-case",
            "--line-number",
            "--column",
            "--no-heading",
            "--",
        ])
        .arg(q)
        .arg(".");
    } else {
        cmd.arg("--files");
    }
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let result = consume(&mut child.stdout.take().unwrap());
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result?;
    if matches!(status.code(), Some(0 | 1)) {
        Ok(())
    } else {
        Err(io::Error::other(format!("rg exited with {status}")))
    }
}
