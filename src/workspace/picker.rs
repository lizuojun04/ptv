use super::*;
use serde::{Deserialize, Serialize};
use std::{
    env,
    io::Write,
    os::unix::net::{UnixListener, UnixStream},
    process::Command,
    thread,
};

#[derive(Serialize, Deserialize)]
pub enum Query {
    Grep(String),
    Preview(PathBuf, usize, usize),
    Close,
}
const SOCKET: &str = "PTV_PICKER_SOCKET";
pub struct Bridge(PathBuf);
impl Drop for Bridge {
    fn drop(&mut self) {
        if let Ok(mut s) = UnixStream::connect(&self.0) {
            let _ = wire::send(&mut s, &Query::Close);
        }
        let _ = fs::remove_file(&self.0);
    }
}
pub fn attach(m: Arc<Mount>, root: &Path, cmd: &mut Command) -> io::Result<Bridge> {
    let socket = m.root.parent().unwrap().join("picker");
    let listener = UnixListener::bind(&socket)?;
    cmd.env(SOCKET, &socket);
    let root = root.to_path_buf();
    thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut s) = conn else { break };
            let Ok(q) = wire::recv(&mut s) else { continue };
            if matches!(q, Query::Close) {
                break;
            }
            let m = m.clone();
            let root = root.clone();
            thread::spawn(move || {
                let _ = render(&m, &root, q, &mut s);
            });
        }
    });
    Ok(Bridge(socket))
}
pub fn rows(reply: io::Result<Reply>, matches: bool, out: &mut impl Write) -> io::Result<()> {
    let Reply::Search(data) = reply? else {
        return Err(io::Error::other("Invalid search response"));
    };
    let rows = flate2::read::GzDecoder::new(&data[..]);
    crate::external::picker::read_rows(&mut io::BufReader::new(rows), matches, out)
}
fn render(m: &Mount, root: &Path, q: Query, out: &mut impl Write) -> io::Result<()> {
    match q {
        Query::Close => Ok(()),
        Query::Grep(q) => rows(
            m.request(Request::Search(m.remote(root), Some(q))),
            true,
            out,
        ),
        Query::Preview(path, line, height) => {
            let local = m.resolve(root, &path);
            let Reply::Preview(start, rows) =
                m.request(Request::Preview(m.remote(&local), line))?
            else {
                return Err(io::Error::other("Invalid preview response"));
            };
            let offset = line
                .saturating_sub(start + height / 2 + 1)
                .min(rows.len().saturating_sub(height));
            let mut out = io::BufWriter::new(out);
            for (index, row) in rows.iter().enumerate().skip(offset) {
                let n = start + index + 1;
                let colour = if line == n { 36 } else { 90 };
                writeln!(
                    out,
                    "\x1b[{colour}m{n:>5} \x1b[0m{}",
                    rich::clean(&String::from_utf8_lossy(row))
                )?;
            }
            out.flush()
        }
    }
}
pub fn run(query: Query) -> io::Result<bool> {
    let Some(path) = env::var_os(SOCKET) else {
        return Ok(false);
    };
    let mut stream = UnixStream::connect(path)?;
    wire::send(&mut stream, &query)?;
    io::copy(&mut stream, &mut io::stdout().lock())?;
    Ok(true)
}
