//! Speech models: the catalog of the tinyasr repository, downloads unpacked into Application Support.
//! Network and gzip go through the system's curl and gunzip (on every Mac), so the app carries neither.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

const CATALOG: &str = "https://api.github.com/repos/dkaraush/tinyasr/contents/models";

/// A model in the repository. `name`: the file stem, e.g. "en-ru-uk"; `size`: bytes to download.
#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub url: String,
}

/// ~/Library/Application Support/TinyVox/models, created on first use.
pub fn dir() -> PathBuf {
    let home = std::env::var_os("HOME").expect("HOME");
    let d = PathBuf::from(home).join("Library/Application Support/TinyVox/models");
    std::fs::create_dir_all(&d).unwrap_or_else(|e| panic!("{}: {e}", d.display()));
    d
}

pub fn path(name: &str) -> PathBuf {
    dir().join(format!("{name}.tzf"))
}

/// Names of the downloaded models, sorted.
pub fn local() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let p = e.ok()?.path();
            (p.extension()? == "tzf").then(|| p.file_stem()?.to_str().map(String::from))?
        })
        .collect();
    v.sort();
    v
}

/// Fetches the catalog on a background thread.
pub fn fetch_catalog(done: impl FnOnce(Result<Vec<Entry>, String>) + Send + 'static) {
    std::thread::spawn(move || done(catalog()));
}

fn catalog() -> Result<Vec<Entry>, String> {
    let out = Command::new("/usr/bin/curl")
        .args(["-fsSL", "--max-time", "20", "-H", "Accept: application/vnd.github+json", CATALOG])
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err("No connection to GitHub".into());
    }
    let list: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("Model list: {e}"))?;
    let mut v: Vec<Entry> = list
        .as_array()
        .ok_or("Model list: not an array")?
        .iter()
        .filter_map(|f| {
            let name = f["name"].as_str()?.strip_suffix(".tzf.gz")?;
            Some(Entry { name: name.into(), size: f["size"].as_u64()?, url: f["download_url"].as_str()?.into() })
        })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    if v.is_empty() {
        return Err("No models in the repository".into());
    }
    Ok(v)
}

/// Downloads and unpacks `e` on a background thread; `progress` gets 0..1 now and then.
pub fn download(
    e: Entry,
    progress: impl Fn(f64) + Send + 'static,
    done: impl FnOnce(Result<(), String>) + Send + 'static,
) {
    std::thread::spawn(move || {
        let part = dir().join(format!("{}.tzf.part", e.name));
        let r = fetch(&e, &part, &progress).and_then(|()| {
            std::fs::rename(&part, path(&e.name)).map_err(|err| format!("{}: {err}", part.display()))
        });
        if r.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        done(r);
    });
}

/// curl -> (bytes counted here) -> gunzip -> `part`.
fn fetch(e: &Entry, part: &PathBuf, progress: &impl Fn(f64)) -> Result<(), String> {
    let file = std::fs::File::create(part).map_err(|err| format!("{}: {err}", part.display()))?;
    let mut curl = Command::new("/usr/bin/curl")
        .args(["-fsSL", "--retry", "2", &e.url])
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|err| format!("curl: {err}"))?;
    let mut gunzip = Command::new("/usr/bin/gunzip")
        .arg("-c")
        .stdin(Stdio::piped())
        .stdout(file)
        .spawn()
        .map_err(|err| format!("gunzip: {err}"))?;
    let mut src = curl.stdout.take().expect("curl stdout");
    let mut dst = gunzip.stdin.take().expect("gunzip stdin");
    let mut buf = vec![0u8; 1 << 16];
    let (mut got, mut shown) = (0u64, -1i64);
    loop {
        let n = src.read(&mut buf).map_err(|err| format!("Download: {err}"))?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n]).map_err(|err| format!("Unpacking: {err}"))?;
        got += n as u64;
        let pct = (got * 100 / e.size.max(1)) as i64;
        if pct != shown {
            shown = pct;
            progress(got as f64 / e.size.max(1) as f64);
        }
    }
    drop(dst);
    let ok_curl = curl.wait().map_err(|err| format!("curl: {err}"))?.success();
    let ok_gunzip = gunzip.wait().map_err(|err| format!("gunzip: {err}"))?.success();
    match (ok_curl, ok_gunzip) {
        (false, _) => Err("Could not download the model".into()),
        (_, false) => Err("Could not unpack the model".into()),
        _ => Ok(()),
    }
}
