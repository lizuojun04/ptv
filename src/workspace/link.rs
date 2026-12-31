use super::wire::*;
use std::{
    collections::HashMap,
    env,
    io::{self, BufRead, BufReader, Write},
    process::{Child, ChildStdout, Command, Stdio},
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread,
    time::Duration,
};

type Call = (Request, mpsc::Sender<io::Result<Reply>>);
pub type Pending = mpsc::Receiver<io::Result<Reply>>;
pub enum Event {
    Online,
    Offline,
    Changed(Vec<std::path::PathBuf>),
    Revision(Box<Revision>),
}
#[derive(Clone)]
#[cfg_attr(test, derive(Default))]
pub struct Link(Arc<Mutex<Option<mpsc::Sender<Call>>>>);
pub struct Client {
    pub link: Link,
    pub events: mpsc::Receiver<Event>,
    stop: mpsc::Sender<()>,
}
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}
fn offline() -> io::Error {
    io::Error::other(" Offline")
}
impl Link {
    pub fn submit(&self, req: Request) -> Pending {
        let (tx, rx) = mpsc::channel();
        if let Some(sender) = self.0.lock().unwrap().as_ref() {
            let _ = sender.send((req, tx));
        }
        rx
    }
    pub fn call(&self, req: Request) -> io::Result<Reply> {
        self.submit(req).recv().map_err(|_| offline())?
    }
}
pub fn poll(rx: &Pending) -> Option<io::Result<Reply>> {
    match rx.try_recv() {
        Ok(v) => Some(v),
        Err(mpsc::TryRecvError::Disconnected) => Some(Err(offline())),
        _ => None,
    }
}
pub fn ssh(host: &str) -> Command {
    let mut c = Command::new("ssh");
    c.args([
        "-T",
        "-oBatchMode=yes",
        "-oRemoteCommand=none",
        "-oConnectTimeout=10",
        "-oServerAliveInterval=5",
        "-oServerAliveCountMax=2",
        "--",
        host,
    ]);
    c
}
pub(crate) struct Session {
    pub child: Child,
    pub reader: Option<BufReader<ChildStdout>>,
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
pub(crate) fn bootstrap(host: &str) -> io::Result<Session> {
    static SHA: OnceLock<String> = OnceLock::new();
    let exe = env::current_exe()?;
    if SHA.get().is_none() {
        let out = Command::new("sha256sum").arg(&exe).output()?;
        if !out.status.success() {
            return Err(io::Error::other("Cannot fingerprint executable"));
        }
        let _ = SHA.set(String::from_utf8_lossy(&out.stdout[..64]).into_owned());
    }
    let digest = SHA.get().unwrap();
    let command = format!(
        r#"set -eu
umask 077
export PATH="$HOME/.local/bin:$PATH"
cd "$HOME"
dir="$HOME/.cache/ptv/hosts"
hash={digest}
bin="$dir/$hash"
if ! test -x "$bin"; then
    mkdir -p "$dir"
    tmp=$(mktemp "$dir/upload.XXXXXXXX")
    trap 'rm -f "$tmp"' EXIT
    echo PTV_UPLOAD
    read -r size
    head -c "$size" | gzip -dc > "$tmp"
    test "$(sha256sum < "$tmp" | cut -c1-64)" = "$hash"
    chmod 700 "$tmp"
    mv -f "$tmp" "$bin"
fi
echo PTV_READY
exec "$bin" --bridge"#
    );
    let mut child = ssh(host)
        .arg(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut r = BufReader::new(child.stdout.take().unwrap());
    let mut s = Session {
        child,
        reader: None,
    };
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 {
            return Err(io::Error::other(format!("Could not start ptv on {host}")));
        }
        match line.trim() {
            "PTV_READY" => break,
            "PTV_UPLOAD" => {
                use flate2::{Compression, write::GzEncoder};
                let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
                io::copy(&mut std::fs::File::open(&exe)?, &mut gzip)?;
                let bytes = gzip.finish()?;
                let w = s.child.stdin.as_mut().unwrap();
                writeln!(w, "{}", bytes.len())?;
                w.write_all(&bytes)?;
                w.flush()?;
            }
            _ => (),
        }
    }
    s.reader = Some(r);
    Ok(s)
}
impl Client {
    pub fn connect(host: &str) -> io::Result<Self> {
        let mut session = crate::host::files(host)?;
        let (notify, events) = mpsc::channel();
        let (stop, done) = mpsc::channel();
        let link = Link(Arc::default());
        let host = host.to_owned();
        let state = link.clone();
        let (started, ready) = mpsc::channel();
        thread::spawn(move || {
            let mut first = Some(started);
            loop {
                let Ok(mut input) = session.try_clone() else {
                    return;
                };
                let Ok(mut reader) = session.try_clone() else {
                    return;
                };
                let (out, rx) = mpsc::channel::<Call>();
                let pending = Arc::new(Mutex::new(
                    HashMap::<u64, mpsc::Sender<io::Result<Reply>>>::new(),
                ));
                let tickets = pending.clone();
                let writer = thread::spawn(move || {
                    for (id, (request, reply)) in rx.into_iter().enumerate() {
                        let id = 1 + id as u64;
                        tickets.lock().unwrap().insert(id, reply);
                        if send(&mut input, &(id, request)).is_err() {
                            break;
                        }
                    }
                });
                let tickets = pending.clone();
                let updates = notify.clone();
                let receiver = thread::spawn(move || {
                    while let Ok((id, msg)) = recv::<Answer>(&mut reader) {
                        if id == 0 {
                            match msg {
                                Ok(Reply::Changed(paths)) => {
                                    let _ = updates.send(Event::Changed(paths));
                                }
                                Ok(Reply::Revision(update)) => {
                                    let _ = updates.send(Event::Revision(update));
                                }
                                _ => (),
                            }
                        } else if let Some(tx) = tickets.lock().unwrap().remove(&id) {
                            let _ = tx.send(msg.map_err(io::Error::from));
                        }
                    }
                });
                *state.0.lock().unwrap() = Some(out);
                if let Some(tx) = first.take() {
                    let _ = tx.send(());
                } else {
                    let _ = notify.send(Event::Online);
                }
                while !receiver.is_finished() && !writer.is_finished() {
                    if !matches!(
                        done.recv_timeout(Duration::from_millis(60)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        let _ = session.shutdown(std::net::Shutdown::Both);
                        return;
                    }
                }
                *state.0.lock().unwrap() = None;
                let _ = session.shutdown(std::net::Shutdown::Both);
                let _ = writer.join();
                let _ = receiver.join();
                pending.lock().unwrap().clear();
                let _ = notify.send(Event::Offline);
                let mut delay = 1;
                loop {
                    if !matches!(
                        done.recv_timeout(Duration::from_secs(delay)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        return;
                    }
                    match crate::host::files(&host) {
                        Ok(s) => {
                            session = s;
                            break;
                        }
                        Err(_) => delay = (delay * 2).min(15),
                    }
                }
            }
        });
        ready.recv().map_err(|_| offline())?;
        Ok(Self { link, events, stop })
    }
}
