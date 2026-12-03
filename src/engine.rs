//! Recognition thread: owns the loaded model, runs one tinyasr session per recording.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Instant;

use tinyasr::{Event, Models, Options, Session, Word};

const THREADS: usize = 4;
const BEAM: usize = 4;

pub enum Cmd {
    /// Load a model (.tzf); `system`: the user's language (BCP 47, e.g. "ru-RU"), see `pick_langs`.
    Load { model: PathBuf, system: String },
    Start(u64),
    Audio(Vec<f32>),
    Stop,
    Cancel,
}

pub enum Out {
    /// Live text: `stable` (full-context decode), `tail` (newest streaming guess).
    Live { id: u64, stable: String, tail: String },
    /// Also when a recording could not run (no model loaded): the main thread then just closes it.
    Final { id: u64, text: String },
    /// A model file that does not load (e.g. a broken download).
    Failed { model: PathBuf, error: String },
}

pub fn start(vad: PathBuf, out: impl Fn(Out) + Send + 'static) -> Sender<Cmd> {
    let vad = std::fs::read(&vad).unwrap_or_else(|e| panic!("{}: {e}", vad.display()));
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("asr".into())
        .spawn(move || {
            unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0) };
            run(&vad, &rx, &out);
        })
        .expect("spawn asr thread");
    tx
}

/// The model knows the system language: only that one. Its English speech still comes out in English, while a
/// language guess costs a full pass per language and confuses neighbours (en-ru-uk: Russian heard as Ukrainian).
/// Otherwise all of the model's languages, the recognizer picking per sentence.
fn pick_langs(m: &Models, system: &str) -> Vec<String> {
    let base = |c: &str| c.split(['-', '_']).next().unwrap_or(c).to_ascii_lowercase();
    let langs = m.langs();
    match langs.iter().find(|l| base(l) == base(system)) {
        Some(l) => vec![l.to_string()],
        None => langs.iter().map(|l| l.to_string()).collect(),
    }
}

fn load(model: &PathBuf, vad: &[u8], system: &str) -> Result<(Models, Vec<String>), String> {
    let t = Instant::now();
    let asr = Mapped::open(model)?;
    let mut m = Models::load(tinyasr::Files { asr: asr.bytes(), vad })?;
    drop(asr);
    m.set_threads(THREADS);
    let langs = pick_langs(&m, system);
    // Warm-up: starts the worker threads and fills the buffer pool before the first real recording.
    let mut s = new_session(&m, &langs);
    s.push(&vec![0.0; 16_000]);
    s.finish();
    drop(s);
    eprintln!("tinyvox: {} ({}) ready in {:?}", model.display(), langs.join(","), t.elapsed());
    Ok((m, langs))
}

/// A model file mapped read-only: `Models::load` copies what it keeps, so the 30-40 MB of the file never sit on the
/// heap (read into it, they stayed in the process after the free: malloc keeps blocks that size). A download replaces
/// the file by rename, which leaves a mapping of the old one intact.
struct Mapped {
    p: *mut libc::c_void,
    len: usize,
}

impl Mapped {
    fn open(path: &PathBuf) -> Result<Mapped, String> {
        use std::os::fd::AsRawFd;
        let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let len = f.metadata().map_err(|e| e.to_string())?.len() as usize;
        if len == 0 {
            return Err("empty model file".into());
        }
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0) };
        if p == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(Mapped { p, len })
    }

    fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.p.cast(), self.len) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.p, self.len) };
    }
}

fn new_session<'m>(m: &'m Models, langs: &[String]) -> Session<'m> {
    let t0 = Instant::now();
    let codes: Vec<&str> = langs.iter().map(String::as_str).collect();
    Session::new(
        m,
        &codes,
        Options {
            start_lang: langs[0].clone(),
            clock: Some(Box::new(move || t0.elapsed().as_secs_f64())),
            beam: BEAM,
            ..Default::default()
        },
    )
}

fn run(vad: &[u8], rx: &Receiver<Cmd>, out: &impl Fn(Out)) {
    let mut loaded: Option<(Models, Vec<String>)> = None;
    let mut next: Option<Cmd> = None;
    loop {
        let cmd = match next.take() {
            Some(c) => c,
            None => match rx.recv() {
                Ok(c) => c,
                Err(_) => return,
            },
        };
        match cmd {
            Cmd::Load { model, system } => {
                drop(loaded.take()); // free the old model first
                match load(&model, vad, &system) {
                    Ok(l) => loaded = Some(l),
                    Err(error) => out(Out::Failed { model, error }),
                }
            }
            Cmd::Start(id) => match &loaded {
                Some((m, langs)) => next = record(m, langs, id, rx, out),
                None => out(Out::Final { id, text: String::new() }),
            },
            Cmd::Audio(_) | Cmd::Stop | Cmd::Cancel => {}
        }
    }
}

/// One recording. Returns a command that ended it early (the main thread cancels before sending those).
fn record(models: &Models, langs: &[String], id: u64, rx: &Receiver<Cmd>, out: &impl Fn(Out)) -> Option<Cmd> {
    let mut s = new_session(models, langs);
    let mut text = Transcript::default();
    let mut pending: Option<Cmd> = None;
    loop {
        let cmd = match pending.take() {
            Some(c) => c,
            None => rx.recv().ok()?,
        };
        match cmd {
            Cmd::Audio(mut x) => {
                // Push everything queued at once: one call, one UI update.
                loop {
                    match rx.try_recv() {
                        Ok(Cmd::Audio(y)) => x.extend_from_slice(&y),
                        Ok(c) => {
                            pending = Some(c);
                            break;
                        }
                        Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
                    }
                }
                if text.apply(s.push(&x)) {
                    out(Out::Live { id, stable: text.stable(), tail: text.tail.clone() });
                }
            }
            Cmd::Stop => {
                let t = Instant::now();
                text.apply(s.finish());
                eprintln!("tinyvox: finish {:?}", t.elapsed());
                out(Out::Final { id, text: text.final_text() });
                return None;
            }
            Cmd::Cancel => return None,
            c @ (Cmd::Start(_) | Cmd::Load { .. }) => return Some(c),
        }
    }
}

#[derive(Default)]
struct Transcript {
    committed: String,
    open: String,
    tail: String,
}

impl Transcript {
    /// Applies events; true if the visible text changed.
    fn apply(&mut self, events: Vec<Event>) -> bool {
        let mut changed = false;
        for e in events {
            match e {
                Event::Commit(w) => {
                    append(&mut self.committed, &w);
                    self.open.clear();
                    self.tail.clear();
                    changed = true;
                }
                Event::Partial { open, tail } => {
                    self.open = join(&open);
                    self.tail = join(&tail);
                    changed = true;
                }
                Event::Language(_) | Event::Eou { .. } => {}
            }
        }
        changed
    }

    fn stable(&self) -> String {
        glue(&self.committed, &self.open)
    }

    fn final_text(&self) -> String {
        let t = glue(&glue(&self.committed, &self.open), &self.tail);
        // At finish an unfinished sentence ends in "..." (cut off mid-thought): dictation leaves it bare.
        let t = t.trim();
        t.strip_suffix("...").unwrap_or(t).trim_end().to_string()
    }
}

fn join(words: &[Word]) -> String {
    let mut s = String::new();
    append(&mut s, words);
    s
}

fn append(s: &mut String, words: &[Word]) {
    for w in words {
        if !s.is_empty() && !w.join {
            s.push(' ');
        }
        s.push_str(&w.text);
    }
}

fn glue(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (_, true) => a.to_string(),
        (true, false) => b.to_string(),
        (false, false) => format!("{a} {b}"),
    }
}
