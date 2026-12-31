use super::*;
use state::{Shared, State};
use std::{net::Shutdown, os::unix::fs::DirBuilderExt};

pub fn serve() -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir())?;
    let lock = fs::File::create(dir().join("host.lock"))?;
    if lock.try_lock().is_err() {
        return Ok(());
    }
    let state = State::new()?;
    let _ = fs::remove_file(socket());
    let listener = UnixListener::bind(socket())?;
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(socket(), fs::Permissions::from_mode(0o600))?;
    mesh::supervise(state.clone());
    for stream in listener.incoming() {
        let stream = stream?;
        let state = state.clone();
        thread::spawn(move || {
            let _ = dispatch(stream, state);
        });
    }
    Ok(())
}
pub fn bridge() -> io::Result<()> {
    let mut s = dial()?;
    send(&mut s, &Access::Peer)?;
    let mut w = s.try_clone()?;
    thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut w);
        let _ = w.shutdown(Shutdown::Write);
    });
    let mut out = io::stdout().lock();
    use io::{Read, Write};
    let mut buf = [0; 65536];
    loop {
        let n = s.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        out.write_all(&buf[..n])?;
        out.flush()?
    }
}
fn admin(cmd: Admin, state: &Shared) -> io::Result<Catalog> {
    match cmd {
        Admin::List | Admin::Stop => (),
        Admin::Last(id, n) => {
            let mut s = state.lock().unwrap();
            s.change(|db| {
                db.last = Some((id, n));
                Ok(())
            })?;
        }
        Admin::Connect(alias, expected) => mesh::connect(state, alias, expected, false)?,
        Admin::Disconnect(alias) => {
            let mut s = state.lock().unwrap();
            s.change(|db| {
                db.aliases
                    .remove(&alias)
                    .ok_or_else(|| io::Error::other("No such connection"))
            })?;
            for p in s
                .peers
                .values()
                .filter(|p| p.alias.as_ref() == Some(&alias))
            {
                p.close()
            }
            s.notify()
        }
    }
    Ok(state.lock().unwrap().catalog())
}
fn dispatch(mut stream: UnixStream, state: Shared) -> io::Result<()> {
    match recv(&mut stream)? {
        Access::Admin(cmd) => {
            let stop = matches!(cmd, Admin::Stop);
            answer(&mut stream, admin(cmd, &state))?;
            if stop {
                let _ = fs::remove_file(socket());
                std::process::exit(0)
            }
            Ok(())
        }
        Access::Peer => mesh::incoming(stream, state),
        Access::Watch => {
            let (tx, rx) = mpsc::sync_channel(1);
            tx.send(()).unwrap();
            state.lock().unwrap().viewers.push(tx);
            loop {
                if rx.recv_timeout(Duration::from_secs(30)).is_err() {
                    use rustix::event::{PollFd, PollFlags, Timespec, poll};
                    let mut fds = [PollFd::new(&stream, PollFlags::IN)];
                    if poll(&mut fds, Some(&Timespec::default()))? != 0 {
                        return Ok(());
                    }
                    continue;
                }
                let view = state.lock().unwrap().catalog();
                send(&mut stream, &view)?
            }
        }
        Access::Route(id) => {
            let s = state.lock().unwrap();
            if id == s.me.id {
                drop(s);
                service(stream, state)
            } else if let Some(peer) = s.outgoing(&id).cloned() {
                drop(s);
                peer.route(stream)
            } else {
                drop(s);
                answer::<()>(
                    &mut stream,
                    Err(io::Error::other("Offline · connect directly via SSH")),
                )
            }
        }
    }
}
pub fn service(mut stream: UnixStream, state: Shared) -> io::Result<()> {
    answer(&mut stream, Ok(()))?;
    match recv(&mut stream)? {
        Service::Files => workspace::server::serve(stream),
        Service::Manage(op) => {
            let res = state.lock().unwrap().op(op);
            answer(&mut stream, res)
        }
    }
}
