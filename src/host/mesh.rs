use super::*;
use state::{Shared, State};
use std::{
    io::{Read, Write},
    net::Shutdown,
    sync::atomic::{AtomicUsize, Ordering},
};
static NEXT: AtomicUsize = AtomicUsize::new(1);
fn next() -> usize {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Card {
    pub id: String,
    pub name: String,
    pub version: (u64, u64),
    pub links: BTreeSet<String>,
}
#[derive(Serialize, Deserialize)]
enum Packet {
    State(Card),
    Windows(Vec<Summary>),
    Start(usize),
    Data(usize, Vec<u8>),
    End(usize),
    Close,
}
type Pipes = Arc<Mutex<BTreeMap<usize, UnixStream>>>;
pub(super) struct Peer {
    pub id: String,
    pub alias: Option<String>,
    pub windows: Mutex<Vec<Summary>>,
    tx: mpsc::Sender<(Packet, Option<mpsc::SyncSender<()>>)>,
    pipes: Pipes,
}
impl Peer {
    fn send(&self, msg: Packet) {
        let _ = self.tx.send((msg, None));
    }
    pub fn close(&self) {
        self.send(Packet::Close)
    }
    fn pump(&self, key: usize, mut stream: UnixStream) -> io::Result<()> {
        let tx = self.tx.clone();
        let pipes = self.pipes.clone();
        pipes.lock().unwrap().insert(key, stream.try_clone()?);
        thread::spawn(move || {
            let mut buf = [0; 65536];
            // Keep large media transfers bounded without blocking topology updates.
            while let Ok(n) = stream.read(&mut buf) {
                let (drain, ack) = mpsc::sync_channel(0);
                if n == 0
                    || tx
                        .send((Packet::Data(key, buf[..n].to_vec()), Some(drain)))
                        .is_err()
                    || ack.recv().is_err()
                {
                    break;
                }
            }
            if pipes.lock().unwrap().remove(&key).is_some() {
                let _ = tx.send((Packet::End(key), None));
            }
        });
        Ok(())
    }
    pub fn route(&self, stream: UnixStream) -> io::Result<()> {
        let key = next();
        self.send(Packet::Start(key));
        self.pump(key, stream)
    }
    fn receive(&self, state: &Shared, reader: &mut impl Read) -> io::Result<()> {
        loop {
            match recv::<Packet>(reader)? {
                Packet::State(card) => {
                    state.lock().unwrap().learn(card)?;
                }
                Packet::Windows(w) if self.alias.is_some() => {
                    *self.windows.lock().unwrap() = w;
                    state.lock().unwrap().notify();
                }
                // Only the authenticated SSH initiator may open a service on this host.
                Packet::Start(key) if self.alias.is_none() => {
                    let (a, b) = UnixStream::pair()?;
                    self.pump(key, a)?;
                    let state = state.clone();
                    thread::spawn(move || {
                        let _ = daemon::service(b, state);
                    });
                }
                Packet::Data(key, bytes) => {
                    let stream = self
                        .pipes
                        .lock()
                        .unwrap()
                        .get(&key)
                        .map(UnixStream::try_clone)
                        .transpose()?;
                    if let Some(mut s) = stream
                        && s.write_all(&bytes).is_err()
                    {
                        let _ = s.shutdown(Shutdown::Both);
                    }
                }
                Packet::End(key) => {
                    if let Some(s) = self.pipes.lock().unwrap().remove(&key) {
                        let _ = s.shutdown(Shutdown::Both);
                    }
                }
                _ => return Ok(()),
            }
        }
    }
}

impl State {
    pub fn outgoing(&self, id: &str) -> Option<&Arc<Peer>> {
        self.peers
            .values()
            .find(|p| p.id == id && p.alias.is_some())
    }
    fn broadcast(&self, card: &Card) {
        for p in self.peers.values() {
            if p.id != card.id {
                p.send(Packet::State(card.clone()))
            }
        }
    }
    pub fn publish(&mut self) {
        self.me.version.1 += 1;
        self.me.links = self.peers.values().map(|p| p.id.clone()).collect();
        self.broadcast(&self.me);
        self.notify();
    }
    pub fn publish_windows(&mut self) {
        for p in self.peers.values().filter(|p| p.alias.is_none()) {
            p.send(Packet::Windows(self.summaries()))
        }
        self.notify()
    }
    fn learn(&mut self, card: Card) -> io::Result<()> {
        if card.id == self.me.id
            || self
                .cards
                .get(&card.id)
                .is_some_and(|c| c.version >= card.version)
        {
            return Ok(());
        }
        if self.db.known.get(&card.id) != Some(&card.name) {
            self.change(|db| {
                db.known.insert(card.id.clone(), card.name.clone());
                Ok(())
            })?;
        }
        self.broadcast(&card);
        self.cards.insert(card.id.clone(), card);
        self.notify();
        Ok(())
    }
}
fn check(state: &State, card: &Card, expected: Option<&str>) -> io::Result<()> {
    if card.id == state.me.id {
        return Err(io::Error::other("Already on this host"));
    }
    if expected.is_some_and(|id| id != card.id) {
        return Err(io::Error::other("SSH alias points to a different host"));
    }
    Ok(())
}
fn hello(state: &Shared) -> (Card, Vec<Summary>) {
    let s = state.lock().unwrap();
    (s.me.clone(), s.summaries())
}
fn register(
    state: &Shared,
    card: Card,
    windows: Vec<Summary>,
    alias: Option<String>,
    reconnect: bool,
    mut writer: impl Write + Send + 'static,
) -> io::Result<usize> {
    let mut s = state.lock().unwrap();
    check(&s, &card, None)?;
    if let Some(a) = &alias {
        if reconnect && s.db.aliases.get(a) != Some(&card.id) {
            return Err(io::Error::other("Connection cancelled"));
        }
        if s.db.aliases.get(a) != Some(&card.id) {
            s.change(|db| {
                db.aliases.insert(a.clone(), card.id.clone());
                Ok(())
            })?;
        }
    }
    s.learn(card.clone())?;
    let (tx, rx) = mpsc::channel();
    let p = Arc::new(Peer {
        id: card.id,
        alias,
        windows: Mutex::new(windows),
        tx,
        pipes: Default::default(),
    });
    thread::spawn(move || {
        for (msg, ack) in rx {
            let done = send(&mut writer, &msg).is_err() || matches!(msg, Packet::Close);
            if let Some(tx) = ack {
                let _ = tx.send(());
            }
            if done {
                break;
            }
        }
    });
    for c in s.cards.values() {
        if c.id != p.id {
            p.send(Packet::State(c.clone()))
        }
    }
    if p.alias.is_none() {
        p.send(Packet::Windows(s.summaries()))
    }
    let key = next();
    s.peers.insert(key, p);
    s.publish();
    Ok(key)
}
fn run(state: &Shared, key: usize, reader: &mut impl Read) -> io::Result<()> {
    let p = state.lock().unwrap().peers[&key].clone();
    let result = p.receive(state, reader);
    let mut s = state.lock().unwrap();
    s.peers.remove(&key);
    s.publish();
    drop(s);
    p.close();
    for stream in std::mem::take(&mut *p.pipes.lock().unwrap()).into_values() {
        let _ = stream.shutdown(Shutdown::Both);
    }
    result
}
pub fn incoming(mut stream: UnixStream, state: Shared) -> io::Result<()> {
    send(&mut stream, &hello(&state))?;
    let card = recv(&mut stream)?;
    let key = register(&state, card, vec![], None, false, stream.try_clone()?)?;
    run(&state, key, &mut stream)
}
pub fn connect(
    state: &Shared,
    alias: String,
    expected: Option<String>,
    reconnect: bool,
) -> io::Result<()> {
    if workspace::target(&format!("{alias}:")).map(|p| p.0) != Some(&alias) {
        return Err(io::Error::other("Enter an SSH alias"));
    }
    let expected = {
        let mut s = state.lock().unwrap();
        if let Some(p) = s.peers.values().find(|p| p.alias.as_ref() == Some(&alias)) {
            return if expected.is_some_and(|id| p.id != id) {
                Err(io::Error::other("Wrong host"))
            } else {
                Ok(())
            };
        }
        let known = s.db.aliases.get(&alias).cloned();
        if expected.is_some() && known.is_some() && expected != known {
            return Err(io::Error::other("Alias already assigned"));
        }
        if let Some(waiters) = s.connecting.get_mut(&alias) {
            let (tx, rx) = mpsc::channel();
            waiters.push(tx);
            drop(s);
            let id = rx
                .recv()
                .map_err(io::Error::other)?
                .map_err(io::Error::other)?;
            if expected.is_some_and(|v| v != id) {
                return Err(io::Error::other("Wrong host"));
            }
            return Ok(());
        }
        s.connecting.insert(alias.clone(), vec![]);
        expected.or(known)
    };
    let result = (|| {
        let mut ssh = workspace::link::bootstrap(&alias)?;
        let mut reader = ssh.reader.take().unwrap();
        let (card, windows): (Card, Vec<Summary>) = recv(&mut reader)?;
        let me = {
            let s = state.lock().unwrap();
            check(&s, &card, expected.as_deref())?;
            s.me.clone()
        };
        let mut input = ssh.child.stdin.take().unwrap();
        send(&mut input, &me)?;
        let id = card.id.clone();
        let key = register(state, card, windows, Some(alias.clone()), reconnect, input)?;
        let state = state.clone();
        thread::spawn(move || {
            let _ = run(&state, key, &mut reader);
            drop(ssh);
        });
        pending::replay(&id)?;
        Ok(id)
    })();
    if let Some(waiters) = state.lock().unwrap().connecting.remove(&alias) {
        for tx in waiters {
            let _ = tx.send(
                result
                    .as_ref()
                    .cloned()
                    .map_err(|e: &io::Error| e.to_string()),
            );
        }
    }
    result.map(drop)
}
pub fn supervise(state: Shared) {
    thread::spawn(move || {
        let mut retries = BTreeMap::new();
        loop {
            {
                let s = state.lock().unwrap();
                for (alias, id) in &s.db.aliases {
                    if s.peers.values().any(|p| p.alias.as_ref() == Some(alias)) {
                        retries.remove(alias);
                        continue;
                    }
                    if s.connecting.contains_key(alias) {
                        continue;
                    }
                    let now = std::time::Instant::now();
                    let (at, delay) = retries.entry(alias.clone()).or_insert((now, 1));
                    if *at > now {
                        continue;
                    }
                    *at = now + Duration::from_secs(*delay);
                    *delay = (*delay * 2).min(30);
                    let (state, a, id) = (state.clone(), alias.clone(), id.clone());
                    thread::spawn(move || {
                        let _ = connect(&state, a, Some(id), true);
                    });
                }
            }
            thread::sleep(Duration::from_secs(1));
            if !socket().exists() {
                std::process::exit(0)
            }
        }
    });
}
