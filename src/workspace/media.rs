use super::*;
use lru::LruCache;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
pub(super) const CHUNK: u64 = 256 * 1024;
type Cache = LruCache<(PathBuf, Stamp, u64), Arc<Vec<u8>>>;
pub struct Chunks(Mutex<Cache>);
impl Default for Chunks {
    fn default() -> Self {
        Self(Mutex::new(LruCache::new(256.try_into().unwrap())))
    }
}
pub struct Source {
    m: Arc<Mount>,
    path: PathBuf,
    version: Stamp,
    pub size: u64,
}
impl Mount {
    pub fn invalidate(&self, path: &Path) {
        self.assets.lock().unwrap().remove(path);
    }
    pub fn source(self: &Arc<Self>, p: &Path) -> io::Result<Source> {
        let path = self.remote(p);
        let cached = self.assets.lock().unwrap().get(p).copied().filter(|&v| {
            self.chunks
                .0
                .lock()
                .unwrap()
                .contains(&(path.clone(), v, 0))
        });
        let Reply::Media(version, size, first) =
            self.request(Request::Media(path.clone(), cached))?
        else {
            return Err(io::Error::other("Missing media metadata"));
        };
        if !first.is_empty() {
            self.chunks
                .0
                .lock()
                .unwrap()
                .put((path.clone(), version, 0), Arc::new(first));
        }
        self.assets.lock().unwrap().insert(p.into(), version);
        Ok(Source {
            m: self.clone(),
            path,
            version,
            size,
        })
    }
}
impl Source {
    fn copy(&self, mut start: u64, end: u64, out: &mut impl Write) -> io::Result<()> {
        // Pipeline consecutive reads without pulling a whole video for a seek.
        let mut pending = std::collections::VecDeque::new();
        let mut next = start - start % CHUNK;
        while start < end {
            while next < end && pending.len() < 4 {
                let key = (self.path.clone(), self.version, next);
                let cached = self.m.chunks.0.lock().unwrap().get(&key).cloned();
                let part = match cached {
                    Some(data) => Ok(data),
                    None => Err(self.m.link.submit(Request::Range(
                        self.path.clone(),
                        self.version,
                        next,
                    ))),
                };
                pending.push_back((key, part));
                next += CHUNK;
            }
            let (key, part) = pending.pop_front().ok_or(io::ErrorKind::UnexpectedEof)?;
            let offset = key.2;
            let data = match part {
                Ok(data) => data,
                Err(rx) => {
                    let Reply::Bytes(bytes) = rx.recv().map_err(io::Error::other)?? else {
                        return Err(io::Error::other("Missing media data"));
                    };
                    let data = Arc::new(bytes);
                    self.m.chunks.0.lock().unwrap().put(key, data.clone());
                    data
                }
            };
            let to = end.min(offset + data.len() as u64);
            if to <= start || start < offset {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            out.write_all(&data[(start - offset) as usize..(to - offset) as usize])?;
            start = to;
        }
        Ok(())
    }
    pub fn download(&self) -> io::Result<tempfile::TempPath> {
        let mut file = tempfile::NamedTempFile::new()?;
        self.copy(0, self.size, &mut file)?;
        Ok(file.into_temp_path())
    }
}

// FFmpeg needs a seekable input to read a trailing MP4 index. Only this one
// revision is reachable through the random loopback URL, never a filesystem.
pub struct Stream {
    pub url: PathBuf,
    pub source: Arc<Source>,
    address: std::net::SocketAddr,
    stopped: Arc<AtomicBool>,
}
impl Drop for Stream {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(30));
    }
}
impl Stream {
    pub fn new(source: Source) -> io::Result<Self> {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        let socket = TcpListener::bind(("127.0.0.1", 0))?;
        let address = socket.local_addr()?;
        let mut random = [0; 24];
        fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
        let target = format!("/{}", URL_SAFE_NO_PAD.encode(random));
        let url = format!("http://{address}{target}").into();
        let source = Arc::new(source);
        let weak = Arc::downgrade(&source);
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = stopped.clone();
        thread::spawn(move || {
            for c in socket.incoming() {
                let Ok(c) = c else { break };
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let key = target.clone();
                let weak = weak.clone();
                thread::spawn(move || {
                    let _ = serve(c, weak, &key);
                });
            }
        });
        Ok(Self {
            url,
            source,
            address,
            stopped,
        })
    }
}
fn serve(mut c: TcpStream, weak: Weak<Source>, target: &str) -> io::Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(5)))?;
    c.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut r = BufReader::new((&c).take(16384)).lines();
    let Some(Ok(line)) = r.next() else {
        return Ok(());
    };
    let mut parts = line.split_whitespace();
    let method = parts.next();
    if !matches!(method, Some("GET" | "HEAD")) || parts.next() != Some(target) {
        return Ok(());
    }
    let Some(source) = weak.upgrade() else {
        return Ok(());
    };
    let size = source.size;
    let (mut start, mut end) = (0, size);
    let mut partial = false;
    for line in r {
        let line = line?;
        if line.is_empty() {
            break;
        }
        if let Some(range) = line.to_ascii_lowercase().strip_prefix("range: bytes=")
            && let Some((a, b)) = range.split_once('-')
        {
            partial = true;
            start = a.parse().map_err(io::Error::other)?;
            if !b.is_empty() {
                end = b
                    .parse::<u64>()
                    .map_err(io::Error::other)?
                    .saturating_add(1)
                    .min(size)
            }
        }
    }
    if start >= end {
        return c.write_all(b"HTTP/1.1 416 Range Not Satisfiable\r\nConnection: close\r\n\r\n");
    }
    if partial {
        write!(
            c,
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{size}\r\n",
            end - 1
        )?;
    } else {
        c.write_all(b"HTTP/1.1 200 OK\r\n")?;
    }
    write!(
        c,
        "Accept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        end - start
    )?;
    if method == Some("GET") {
        source.copy(start, end, &mut c)?
    }
    Ok(())
}
