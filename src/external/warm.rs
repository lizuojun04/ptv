use std::{
    env, fs, io,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
};

/// A single-use server. No file or swap is opened before the user's Ctrl+E.
/// The private pipe also closes if the reader is killed before attaching.
pub struct Warm {
    dir: tempfile::TempDir,
    child: Option<Child>,
}

impl Drop for Warm {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn plain_nvim() -> Option<String> {
    let editor = env::var("EDITOR")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "nvim".into());
    let args = shell_words::split(&editor).ok()?;
    (args.len() == 1 && Path::new(&args[0]).file_name()? == "nvim").then(|| args[0].clone())
}

impl Warm {
    pub fn start() -> Option<Self> {
        let command = plain_nvim()?;
        let dir = tempfile::tempdir().ok()?;
        let child = Command::new(command)
            .args(["--headless", "--embed", "--listen"])
            .arg(dir.path().join("ui"))
            .env("PTV_UI_DIR", dir.path())
            .args(["--cmd", include_str!("warm.lua")])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        Some(Self {
            dir,
            child: Some(child),
        })
    }

    pub fn attach(mut self, file: &Path) -> Option<io::Result<ExitStatus>> {
        let command = plain_nvim()?;
        let path = self.dir.path();
        if !path.join("ready").exists() || self.child.as_mut()?.try_wait().ok()?.is_some() {
            return None;
        }
        fs::write(path.join("file"), file.as_os_str().as_encoded_bytes()).ok()?;
        let result = Command::new(command)
            .arg("--server")
            .arg(path.join("ui"))
            .arg("--remote-ui")
            .status();
        if !path.join("attached").exists() {
            return None;
        }
        let mut server = self.child.take()?;
        // VimLeavePre may detach the only UI before slow plugin shutdown.
        std::thread::spawn(move || {
            let _ = server.wait();
        });
        Some(result)
    }
}
