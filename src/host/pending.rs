use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as ENCODE};

fn directory(id: &str) -> PathBuf {
    dir().join("pending").join(ENCODE.encode(id))
}
pub fn defer(id: &str, n: u64, rev: u64, view: &View) -> io::Result<()> {
    let queue = directory(id);
    fs::create_dir_all(&queue)?;
    let name = fs::read_to_string("/proc/sys/kernel/random/uuid")?;
    workspace::draft::store(
        &queue.join(format!("{}.json", name.trim())),
        &serde_json::to_vec(&(n, rev, view))?,
    )
}
// A reconnect and a new attachment can race. Serialize replay across processes.
pub fn replay(id: &str) -> io::Result<()> {
    let queue = directory(id);
    let lock = match fs::File::open(&queue) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    lock.lock()?;
    for entry in fs::read_dir(queue)? {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let (n, rev, view) = serde_json::from_slice(&fs::read(&path)?)?;
        match window(id, Op::Save(n, rev, view)) {
            Ok(w) => {
                if w.number != n && list()?.last == Some((id.to_string(), n)) {
                    last(id.into(), w.number)?
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        fs::remove_file(path)?;
    }
    Ok(())
}
