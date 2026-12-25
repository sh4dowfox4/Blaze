//! A minimal mock of every upstream service, with fault injection.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq)]
pub enum Fault {
    /// Connection drops halfway through the body.
    Truncate,
    /// Right length, wrong content.
    Corrupt,
    /// The body does not arrive for a long time.
    Stall,
}

#[derive(Default)]
struct State {
    routes: HashMap<String, (u16, Vec<u8>)>,
    faults: HashMap<String, Vec<Fault>>,
    hits: HashMap<String, usize>,
}

#[derive(Clone)]
pub struct Mock {
    pub url: String,
    state: Arc<Mutex<State>>,
}

impl Mock {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let state: Arc<Mutex<State>> = Arc::default();
        let shared = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = shared.clone();
                std::thread::spawn(move || serve(stream, &state));
            }
        });
        Self { url, state }
    }

    pub fn put(&self, path: &str, body: impl Into<Vec<u8>>) {
        self.status(path, 200, body);
    }

    pub fn status(&self, path: &str, status: u16, body: impl Into<Vec<u8>>) {
        self.state
            .lock()
            .unwrap()
            .routes
            .insert(path.into(), (status, body.into()));
    }

    pub fn fail(&self, path: &str, faults: &[Fault]) {
        self.state
            .lock()
            .unwrap()
            .faults
            .insert(path.into(), faults.to_vec());
    }

    pub fn hits(&self, path: &str) -> usize {
        *self.state.lock().unwrap().hits.get(path).unwrap_or(&0)
    }

    pub fn total_hits(&self) -> usize {
        self.state.lock().unwrap().hits.values().sum()
    }
}

fn serve(stream: TcpStream, state: &Mutex<State>) -> Option<()> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let path = line.split_whitespace().nth(1)?.to_owned();
    let mut length = 0;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        if header.trim().is_empty() {
            break;
        }
        if let Some(v) = header.to_ascii_lowercase().strip_prefix("content-length:") {
            length = v.trim().parse().ok()?;
        }
    }
    reader.read_exact(&mut vec![0; length]).ok()?;

    let (status, mut body, fault) = {
        let mut state = state.lock().unwrap();
        *state.hits.entry(path.clone()).or_default() += 1;
        let fault = state.faults.get_mut(&path).and_then(Vec::pop);
        let (status, body) = state
            .routes
            .get(&path)
            .cloned()
            .unwrap_or((404, Vec::new()));
        (status, body, fault)
    };
    let mut stream = stream;
    let head = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    match fault {
        Some(Fault::Truncate) => body.truncate(body.len() / 2),
        Some(Fault::Corrupt) => body.iter_mut().for_each(|b| *b ^= 1),
        Some(Fault::Stall) | None => {}
    }
    stream.write_all(head.as_bytes()).ok()?;
    if fault == Some(Fault::Stall) {
        std::thread::sleep(std::time::Duration::from_secs(20));
    }
    stream.write_all(&body).ok()
}
