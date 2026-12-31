use super::*;
use std::process::{Command, Stdio};
pub(super) fn dial() -> io::Result<UnixStream> {
    let path = socket();
    if let Ok(s) = UnixStream::connect(&path) {
        return Ok(s);
    }
    let mut child = Command::new(env::current_exe()?)
        .arg("--daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    for _ in 0..200 {
        if let Ok(s) = UnixStream::connect(&path) {
            thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(s);
        }
        if child.try_wait()?.is_some_and(|s| !s.success()) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    Err(io::Error::other(format!(
        "Cannot start host at {} · run ptv serve for details",
        path.display()
    )))
}
fn admin(cmd: Admin) -> io::Result<Catalog> {
    let mut s = if matches!(cmd, Admin::Stop) {
        UnixStream::connect(socket())?
    } else {
        dial()?
    };
    send(&mut s, &Access::Admin(cmd))?;
    read(&mut s)
}
pub fn list() -> io::Result<Catalog> {
    admin(Admin::List)
}
pub fn watch() -> mpsc::Receiver<Catalog> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        loop {
            if let Ok(mut s) = dial()
                && send(&mut s, &Access::Watch).is_ok()
            {
                while let Ok(c) = recv(&mut s) {
                    if tx.send(c).is_err() {
                        return;
                    }
                }
            }
            thread::sleep(Duration::from_millis(500));
        }
    });
    rx
}
pub fn connect(alias: &str, expected: Option<String>) -> io::Result<Node> {
    admin(Admin::Connect(alias.into(), expected))?
        .nodes
        .into_iter()
        .find(|n| n.aliases.iter().any(|a| a == alias))
        .ok_or_else(|| io::Error::other("Connection closed"))
}
pub fn disconnect(alias: String) -> io::Result<()> {
    admin(Admin::Disconnect(alias)).map(drop)
}
pub fn last(id: String, n: u64) -> io::Result<()> {
    admin(Admin::Last(id, n)).map(drop)
}
fn route(id: &str) -> io::Result<UnixStream> {
    let mut s = dial()?;
    s.set_read_timeout(Some(Duration::from_secs(15)))?;
    send(&mut s, &Access::Route(id.into()))?;
    read::<()>(&mut s)?;
    Ok(s)
}
pub fn files(id: &str) -> io::Result<UnixStream> {
    let mut s = route(id)?;
    s.set_read_timeout(None)?;
    send(&mut s, &Service::Files)?;
    Ok(s)
}
pub fn manage(id: &str, op: Op) -> io::Result<Option<Window>> {
    let mut s = route(id)?;
    send(&mut s, &Service::Manage(op))?;
    read(&mut s)
}
pub fn window(id: &str, op: Op) -> io::Result<Window> {
    manage(id, op)?.ok_or_else(|| io::Error::other("Window unavailable"))
}
pub fn cli(cmd: &str, args: Vec<String>) -> io::Result<()> {
    let arg = || {
        args.first()
            .ok_or_else(|| io::Error::other("Missing argument"))
    };
    match cmd {
        "serve" => return serve(),
        "--daemon" => {
            let _ = rustix::process::setsid();
            env::set_current_dir(home())?;
            return serve();
        }
        "--bridge" => return bridge(),
        "stop" => {
            admin(Admin::Stop)?;
        }
        "connect" => {
            let node = connect(arg()?, None)?;
            println!("{}  {}", node.name, node.id)
        }
        "disconnect" => disconnect(arg()?.clone())?,
        "name" => {
            let id = list()?.local;
            manage(&id, Op::Rename(None, arg()?.clone()))?;
            println!("{}", list()?.node(&id)?.name)
        }
        "hosts" | "hive" => {
            let c = list()?;
            for n in &c.nodes {
                println!(
                    "{}  {}  {}  {}  {}",
                    n.id,
                    n.name,
                    if n.id == c.local {
                        "Local"
                    } else if n.online {
                        "Online"
                    } else {
                        "Offline"
                    },
                    n.aliases.join(","),
                    n.windows
                        .as_ref()
                        .map_or_else(|| "—".into(), |w| format!("{} windows", w.len()))
                );
            }
            if cmd == "hive" {
                for n in &c.nodes {
                    for m in &n.links {
                        if m > &n.id {
                            println!("{} ── {}", n.name, c.node(m)?.name)
                        }
                    }
                }
            }
        }
        "windows" => {
            let c = list()?;
            let n = c.find(args.first().map_or("", String::as_str))?;
            for w in n
                .windows
                .as_ref()
                .ok_or_else(|| io::Error::other("Connect directly via SSH"))?
            {
                println!(
                    "{}:{}  {}  {} tabs  {}",
                    n.name, w.number, w.folder, w.count, w.name
                );
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

pub fn ready(n: &Node) -> io::Result<Node> {
    if n.windows.is_some() {
        return Ok(n.clone());
    }
    connect(
        n.aliases
            .first()
            .ok_or_else(|| io::Error::other("Use ptv connect ALIAS first"))?,
        Some(n.id.clone()),
    )
}
