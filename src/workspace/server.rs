use super::wire::*;
use crate::{
    doc::{Stamp, stamp},
    tree,
    watch::Watch,
};
use std::{
    collections::HashMap,
    env,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

pub fn path(s: String) -> PathBuf {
    match s.as_str() {
        "" | "~" => PathBuf::from(env::var_os("HOME").unwrap()),
        _ if s.starts_with("~/") => PathBuf::from(env::var_os("HOME").unwrap()).join(&s[2..]),
        _ => PathBuf::from(env::var_os("HOME").unwrap()).join(s),
    }
}

fn regular(p: &Path) -> io::Result<()> {
    if !p.metadata()?.is_file() {
        return Err(io::Error::other("Select a regular file"));
    }
    Ok(())
}
fn snapshot(p: &Path) -> io::Result<(Option<Stamp>, Vec<u8>)> {
    for _ in 0..3 {
        match regular(p) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((None, vec![])),
            result => result?,
        }
        let before = stamp(p);
        let data = fs::read(p)?;
        if before.is_some() && stamp(p) == before {
            return Ok((before, data));
        }
    }
    Err(io::Error::other("File is changing during read"))
}
#[derive(Default)]
struct Host {
    copies: HashMap<PathBuf, (Stamp, Vec<u8>)>,
}
impl Host {
    fn load(&mut self, path: PathBuf, since: Option<Stamp>) -> io::Result<Reply> {
        if let Some(version) = since
            && since == stamp(&path)
        {
            if self.copies.get(&path).is_some_and(|(v, _)| *v == version) {
                return Ok(Reply::Same);
            }
            // Restore delta generation on the new Host after a reconnect.
            let (actual, bytes) = snapshot(&path)?;
            if actual == since {
                self.copies.insert(path, (version, bytes));
                return Ok(Reply::Same);
            }
        }
        let (ver, data) = snapshot(&path)?;
        let old = self
            .copies
            .get(&path)
            .filter(|(s, _)| Some(*s) == since)
            .map_or(&[][..], |(_, b)| b);
        let patch = Patch::between(old, &data);
        if let Some(s) = ver {
            self.copies.insert(path, (s, data));
        } else {
            self.copies.remove(&path);
        }
        Ok(Reply::File(ver, patch))
    }
    fn save(&mut self, path: PathBuf, expected: Option<Stamp>, patch: Patch) -> io::Result<Reply> {
        let dest = if path.is_symlink() {
            fs::canonicalize(&path)?
        } else {
            path.clone()
        };
        let dir = dest
            .parent()
            .ok_or_else(|| io::Error::other("Missing parent"))?;
        // Lock the stable parent inode across cooperating helpers, including renames.
        let lock = File::open(dir)?;
        lock.lock()?;
        let (version, base) = snapshot(&path)?;
        if version != expected {
            return self.load(path, expected);
        }
        let next = patch.apply(&base)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        if expected.is_some() {
            temp.as_file()
                .set_permissions(fs::metadata(&dest)?.permissions())?;
        }
        temp.write_all(&next)?;
        temp.as_file().sync_data()?;
        if stamp(&path) != expected {
            return self.load(path, expected);
        }
        if expected.is_some() {
            temp.persist(&dest).map_err(|e| e.error)?;
        } else {
            temp.persist_noclobber(&dest).map_err(|e| e.error)?;
        }
        let (ver, bytes) = snapshot(&path)?;
        if bytes != next {
            return self.load(path, expected);
        }
        let now = ver.ok_or_else(|| io::Error::other("File disappeared during save"))?;
        self.copies.insert(path, (now, next));
        Ok(Reply::Saved(now))
    }
}
fn change(op: Operation, versions: Vec<(PathBuf, Stamp)>) -> io::Result<()> {
    let dir = match &op {
        Operation::Delete(p) | Operation::Move(p, _, true) => {
            Some(File::open(p.parent().unwrap())?)
        }
        _ => None,
    };
    if let Some(dir) = dir {
        dir.lock()?;
        if versions.iter().any(|(p, s)| stamp(p) != Some(*s)) {
            return Err(io::Error::other("File changed · review it before retrying"));
        }
        return mutate(op);
    }
    mutate(op)
}
fn mutate(op: Operation) -> io::Result<()> {
    match op {
        Operation::Create(p, dir) => {
            tree::check_destination(&p)?;
            if dir {
                fs::create_dir_all(p)
            } else {
                fs::create_dir_all(p.parent().unwrap())?;
                File::create_new(p).map(drop)
            }
        }
        Operation::Delete(p) if !p.is_symlink() && p.is_dir() => fs::remove_dir_all(p),
        Operation::Delete(p) => fs::remove_file(p),
        Operation::Move(from, to, cut) => tree::transfer(&from, &to, cut),
    }
}
fn range(path: &Path, ver: Stamp, offset: u64) -> io::Result<Vec<u8>> {
    if stamp(path) != Some(ver) {
        return Err(io::Error::other("Media changed"));
    }
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut data = vec![];
    file.take(super::media::CHUNK).read_to_end(&mut data)?;
    if stamp(path) != Some(ver) {
        return Err(io::Error::other("Media changed"));
    }
    Ok(data)
}
pub fn query(req: Request) -> io::Result<Reply> {
    match req {
        Request::Start(paths) => {
            let paths = paths
                .into_iter()
                .map(|s| {
                    let raw = path(s);
                    let path = match fs::canonicalize(&raw) {
                        Err(e)
                            if e.kind() == io::ErrorKind::NotFound && raw.file_name().is_some() =>
                        {
                            fs::canonicalize(
                                raw.parent()
                                    .filter(|p| !p.as_os_str().is_empty())
                                    .unwrap_or(Path::new(".")),
                            )?
                            .join(raw.file_name().unwrap())
                        }
                        result => result?,
                    };
                    let dir = path.is_dir();
                    Ok((path, dir))
                })
                .collect::<io::Result<_>>()?;
            Ok(Reply::Started(
                env::var("HOME").map_err(io::Error::other)?.into(),
                paths,
            ))
        }
        Request::List(dir) => Ok(Reply::List(tree::entries(&dir)?)),
        Request::Git(root) => {
            let (marks, meta) = tree::git::inspect(&root);
            Ok(Reply::Git(marks, meta))
        }
        Request::Media(p, cached) => {
            regular(&p)?;
            let version = stamp(&p).ok_or(io::ErrorKind::NotFound)?;
            let size = p.metadata()?.len();
            let first = if cached == Some(version) {
                vec![]
            } else {
                range(&p, version, 0)?
            };
            Ok(Reply::Media(version, size, first))
        }
        Request::Range(path, ver, offset) => range(&path, ver, offset).map(Reply::Bytes),
        Request::Search(root, query) => {
            use flate2::{Compression, write::GzEncoder};
            let mut data = GzEncoder::new(Vec::new(), Compression::fast());
            crate::search::rg(&root, query.as_deref().map(AsRef::as_ref), |r| {
                io::copy(r, &mut data).map(drop)
            })?;
            Ok(Reply::Search(data.finish()?))
        }
        Request::Preview(path, line) => {
            use std::io::{BufRead, BufReader};
            regular(&path)?;
            let first = line.saturating_sub(120);
            let mut rows = vec![];
            for row in BufReader::new(File::open(path)?)
                .split(b'\n')
                .take(line + 120)
                .skip(first)
            {
                let row = row?;
                if row.contains(&0) {
                    return Ok(Reply::Preview(0, vec![b"Binary file".to_vec()]));
                }
                rows.push(row);
            }
            Ok(Reply::Preview(first, rows))
        }
        _ => unreachable!(),
    }
}
pub fn serve(stream: std::os::unix::net::UnixStream) -> io::Result<()> {
    let output = std::sync::Arc::new(std::sync::Mutex::new(stream.try_clone()?));
    let respond = move |id: u64, reply: io::Result<Reply>| {
        send(
            &mut *output.lock().unwrap(),
            &(id, reply.map_err(Failure::from)),
        )
    };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut stdin = io::BufReader::new(stream);
        while let Ok(msg) = recv::<(u64, Request)>(&mut stdin) {
            if tx.send(msg).is_err() {
                break;
            }
        }
    });
    let mut watch = Watch::new();
    let mut host = Host::default();
    let mut previous = std::collections::HashSet::new();
    let mut media = HashMap::new();
    let mut directories = std::collections::HashSet::new();
    let mut last = std::time::Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(28)) {
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            Err(_) => (),
            Ok((id, req)) => match req {
                Request::Listen(files, dirs) => {
                    let paths: Vec<_> = files.iter().map(|(p, _)| p.clone()).collect();
                    directories = dirs.iter().cloned().collect();
                    watch.track(paths.clone(), dirs);
                    let changed = files
                        .into_iter()
                        .filter_map(|(p, s)| {
                            let known = s.map(Some).or_else(|| media.get(&p).copied());
                            (!previous.contains(&p) && known.is_some_and(|v| stamp(&p) != v))
                                .then_some(p)
                        })
                        .collect();
                    previous = paths.into_iter().collect();
                    host.copies.retain(|p, _| previous.contains(p));
                    media.retain(|p, _| previous.contains(p));
                    respond(id, Ok(Reply::Changed(changed)))?;
                }
                Request::Media(ref path, _) => {
                    let p = path.clone();
                    let reply = query(req);
                    let stamp = match &reply {
                        Ok(Reply::Media(v, ..)) => Some(*v),
                        _ => None,
                    };
                    media.insert(p, stamp);
                    respond(id, reply)?;
                }
                Request::Get(path, version) => respond(id, host.load(path, version))?,
                Request::Save(path, version, patch) => {
                    respond(id, host.save(path, version, patch))?
                }
                Request::Change(op, versions) => {
                    respond(id, change(op, versions).map(|_| Reply::Same))?
                }
                Request::Git(_) | Request::Search(..) | Request::Preview(..) | Request::List(_) => {
                    let respond = respond.clone();
                    std::thread::spawn(move || {
                        let _ = respond(id, query(req));
                    });
                }
                _ => respond(id, query(req))?,
            },
        }
        if last.elapsed() >= Duration::from_millis(26) {
            let mut files = vec![];
            for path in watch.poll() {
                let listed = path.parent().is_some_and(|d| directories.contains(d));
                if !previous.contains(&path) && !listed {
                    continue;
                }
                if let Some(&(version, _)) = host.copies.get(&path) {
                    match host.load(path.clone(), Some(version)) {
                        Ok(Reply::File(next, patch)) => {
                            respond(
                                0,
                                Ok(Reply::Revision(Box::new(Revision {
                                    path,
                                    previous: version,
                                    version: next,
                                    patch,
                                }))),
                            )?;
                            continue;
                        }
                        Ok(Reply::Same) if !listed => continue,
                        _ => (),
                    }
                }
                files.push(path)
            }
            if !files.is_empty() {
                respond(0, Ok(Reply::Changed(files)))?
            }
            last = std::time::Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Barrier, thread};

    #[test]
    fn competing_helpers_can_commit_only_one_version() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("shared.md");
        fs::write(&p, "base").unwrap();
        let version = stamp(&p);
        let barrier = Barrier::new(2);
        let results = thread::scope(|scope| {
            let run = |text: &str| {
                let mut helper = Host::default();
                helper.load(p.clone(), None).unwrap();
                barrier.wait();
                helper
                    .save(p.clone(), version, Patch::between(b"base", text.as_bytes()))
                    .unwrap()
            };
            let a = scope.spawn(move || run("base A"));
            let b = run("base B");
            [a.join().unwrap(), b]
        });
        let actual = fs::read(&p).unwrap();
        assert!(actual == b"base A" || actual == b"base B");
        assert_eq!(
            results
                .iter()
                .filter(|r| matches!(r, Reply::Saved(_)))
                .count(),
            1
        );
        for r in results {
            match r {
                Reply::File(s, patch) => {
                    assert_eq!(s, stamp(&p));
                    assert_eq!(patch.apply(b"base").unwrap(), actual);
                }
                Reply::Saved(s) => assert_eq!(Some(s), stamp(&p)),
                _ => panic!("unexpected reply"),
            }
        }
    }

    #[test]
    fn replaced_or_deleted_files_reject_stale_saves_and_ranges() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a");
        fs::write(&p, "old").unwrap();
        let v = stamp(&p).unwrap();
        let new = dir.path().join("tmp");
        fs::write(&new, "new").unwrap();
        fs::rename(new, &p).unwrap();
        let mut helper = Host::default();
        let patch = || Patch::between(b"old", b"mine");
        assert!(matches!(
            helper.save(p.clone(), Some(v), patch()).unwrap(),
            Reply::File(Some(_), _)
        ));
        assert!(query(Request::Range(p.clone(), v, 0)).is_err());
        assert_eq!(fs::read(&p).unwrap(), b"new");
        let current = stamp(&p);
        fs::remove_file(&p).unwrap();
        assert!(matches!(
            helper.save(p.clone(), current, patch()).unwrap(),
            Reply::File(None, _)
        ));
        assert!(!p.exists());
        assert!(matches!(
            helper
                .save(p.clone(), None, Patch::between(b"", b""))
                .unwrap(),
            Reply::Saved(_)
        ));
        assert!(p.exists());
    }

    #[test]
    fn file_tree_rejects_removal_after_an_external_change() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("open.md");
        fs::write(&p, "first").unwrap();
        let known = stamp(&p).unwrap();
        fs::write(&p, "second").unwrap();
        assert!(change(Operation::Delete(p.clone()), vec![(p.clone(), known)]).is_err());
        assert_eq!(fs::read(p).unwrap(), b"second");
    }

    #[test]
    fn symlink_saves_preserve_links_and_permissions() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a");
        let link = dir.path().join("alias");
        fs::write(&p, "one").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o750)).unwrap();
        symlink("a", &link).unwrap();
        let mut helper = Host::default();
        helper
            .save(link.clone(), stamp(&link), Patch::between(b"one", b"two"))
            .unwrap();
        assert!(link.is_symlink());
        assert_eq!(fs::read(&p).unwrap(), b"two");
        assert_eq!(p.metadata().unwrap().permissions().mode() & 0o777, 0o750);
    }

    #[test]
    fn both_directions_send_only_changed_bytes_even_in_unicode() {
        let old = format!("{}甲{}", "a".repeat(100_000), "b".repeat(100_000));
        let new = old.replace('甲', "申");
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a");
        let mut helper = Host::default();
        fs::write(&p, &old).unwrap();
        let v = stamp(&p);
        helper.load(p.clone(), None).unwrap();
        fs::write(&p, &new).unwrap();
        let Reply::File(_, patch) = helper.load(p, v).unwrap() else {
            panic!()
        };
        let mut bytes = vec![];
        send(&mut bytes, &patch).unwrap();
        assert!(bytes.len() < 32);
        assert_eq!(
            recv::<Patch>(&mut bytes.as_slice())
                .unwrap()
                .apply(old.as_bytes())
                .unwrap(),
            new.as_bytes()
        );
        assert_eq!(
            Patch::between(new.as_bytes(), old.as_bytes())
                .apply(new.as_bytes())
                .unwrap(),
            old.as_bytes()
        );
    }
}
