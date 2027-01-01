use crate::{engine, store::Store};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};
use walkdir::WalkDir;

#[derive(Clone, Serialize)]
pub struct Model {
    pub path: String,
    pub name: String,
    pub backend: &'static str,
    pub bytes: u64,
}
#[derive(Clone, Serialize)]
pub struct Catalog {
    pub models: Vec<Model>,
    pub engines: Vec<String>,
    pub downloads: Vec<(&'static str, u64)>,
}
#[derive(Default)]
pub struct Cached(pub Mutex<Option<Catalog>>);
static SCAN_GEN: AtomicU64 = AtomicU64::new(0);
pub fn next_scan_gen() -> u64 {
    SCAN_GEN.fetch_add(1, Ordering::AcqRel) + 1
}
pub fn commit_scan(app: &AppHandle, gen: u64, c: Catalog) -> bool {
    if SCAN_GEN.load(Ordering::Acquire) != gen {
        return false;
    }
    *app.state::<Cached>().0.lock().unwrap() = Some(c.clone());
    *app.state::<crate::menu::Available>().0.lock().unwrap() = c.models;
    crate::menu::refresh(app);
    true
}
const DOWNLOADS: [(&str, u64, &str); 3] = [
    (
        "ggml-base.bin",
        147951465,
        "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
    ),
    (
        "ggml-small.bin",
        487601967,
        "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
    ),
    (
        "ggml-large-v3-turbo-q5_0.bin",
        574041195,
        "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
    ),
];
pub fn scan(dir: &Path, custom: &str) -> Catalog {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mut roots = vec![dir.to_owned()];
    if let Some(cache) = std::env::var_os("HF_HOME") {
        roots.push(PathBuf::from(cache).join("hub"));
    }
    if !custom.is_empty() {
        roots.push(PathBuf::from(custom))
    }
    roots.extend(
        [
            ".cache/openwhispr",
            ".cache/whisper",
            ".cache/whisper.cpp",
            ".cache/huggingface/hub",
            ".cache/ggml",
            ".cache/gguf",
            ".cache/whisperkit",
            ".cache/whisper-rs",
            ".cache/whisper-models",
            ".cache/parakeet",
            ".local/share/whisper",
            "Library/Caches/whisper",
            "Library/Application Support/Spokenly/Models",
            "Library/Application Support/app.spokenly/Models",
            "Library/Application Support/open-whispr/models",
            "Library/Application Support/com.goodsnooze.MacWhisper",
            "Library/Application Support/com.pais.handy/models",
            "Library/Application Support/Whisper",
            "Library/Application Support/Whispering/models",
            "Library/Application Support/WhisperKit",
            "Documents/huggingface/models",
            ".local/bin",
        ]
        .map(|p| home.join(p)),
    );
    let mut models = Vec::new();
    let mut engines = vec![];
    for bin in [
        "/opt/homebrew/bin/whisper-cli",
        "/usr/local/bin/whisper-cli",
        "/opt/homebrew/bin/whisper",
        "/usr/local/bin/whisper",
        "/Applications/OpenWhispr.app/Contents/Resources/bin/whisper-server-darwin-arm64",
    ] {
        if Path::new(bin).is_file() {
            engines.push(bin.to_string())
        }
    }
    for root in roots {
        for entry in WalkDir::new(root)
            .max_depth(7)
            .into_iter()
            .filter_entry(|e| {
                !matches!(
                    e.file_name().to_str(),
                    Some("History" | "blobs" | ".locks" | ".git" | "node_modules")
                )
            })
            .flatten()
        {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy();
            let lower = name.to_lowercase();
            if matches!(lower.as_str(), "whisper-cli" | "whisper-server" | "whisper") {
                if p.is_file() {
                    engines.push(p.to_string_lossy().into())
                }
                continue;
            }
            let (path, backend, bytes) =
                if lower == "tokens.txt" && engine::parakeet_dir(p.parent().unwrap()) {
                    let folder = p.parent().unwrap();
                    let bytes = fs::read_dir(folder)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .filter_map(|v| v.metadata().ok())
                        .map(|m| m.len())
                        .sum();
                    (folder, "Parakeet · ONNX", bytes)
                } else if lower.ends_with(".bin")
                    || lower.ends_with(".gguf")
                    || lower.ends_with(".ggml")
                    || lower.ends_with(".pt")
                    || lower.ends_with(".safetensors")
                    || lower.ends_with(".onnx")
                {
                    let bytes = p.metadata().map_or(0, |m| m.len());
                    if bytes < 10_000_000 {
                        continue;
                    }
                    let hint = p.to_string_lossy().to_lowercase();
                    let backend = if engine::ggml(p) && !lower.contains("silero") {
                        "Whisper · Metal"
                    } else if (hint.contains("whisper")
                        || hint.contains("parakeet")
                        || lower.ends_with(".gguf"))
                        && !engine::parakeet_dir(p.parent().unwrap())
                    {
                        "External CLI"
                    } else {
                        continue;
                    };
                    (p, backend, bytes)
                } else {
                    continue;
                };
            let path = path.to_string_lossy().to_string();
            if !models.iter().any(|m: &Model| m.path == path) {
                models.push(Model {
                    name: Path::new(&path)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into(),
                    path,
                    backend,
                    bytes,
                });
            }
        }
    }
    engines.sort();
    engines.dedup();
    models.sort_by_key(|m| {
        (
            m.backend == "External CLI",
            !m.backend.starts_with("Parakeet"),
            m.bytes,
        )
    });
    Catalog {
        models,
        engines,
        downloads: DOWNLOADS.iter().map(|&(n, b, _)| (n, b)).collect(),
    }
}
#[tauri::command]
pub async fn cached_catalog(app: AppHandle) -> Result<Catalog, String> {
    if let Some(cached) = app.state::<Cached>().0.lock().unwrap().clone() {
        return Ok(cached);
    }
    catalog(app).await
}
#[tauri::command]
pub async fn catalog(app: AppHandle) -> Result<Catalog, String> {
    let gen = next_scan_gen();
    let s = app.state::<Store>();
    let models_dir = s.models();
    let folder = s.settings()?.folder;
    let c = tauri::async_runtime::spawn_blocking(move || scan(&models_dir, &folder))
        .await
        .map_err(|e| e.to_string())?;
    commit_scan(&app, gen, c.clone());
    Ok(c)
}
static DOWNLOADING: AtomicBool = AtomicBool::new(false);
#[tauri::command]
pub async fn download(app: AppHandle, name: String) -> Result<String, String> {
    let &(file, size, sha) = DOWNLOADS
        .iter()
        .find(|r| r.0 == name)
        .ok_or("Unknown model")?;
    if DOWNLOADING.swap(true, Ordering::AcqRel) {
        return Err("Another download is running".into());
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        let dir = app.state::<Store>().models();
        let url = format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{file}");
        fetch(&url, &dir, file, size, sha, |done| {
            let _ = app.emit("download-progress", (file, done, size));
        })
        .map_err(|e| e.to_string())
    })
    .await;
    DOWNLOADING.store(false, Ordering::Release);
    result.map_err(|e| e.to_string())?
}
fn fetch(
    url: &str,
    dir: &Path,
    file: &str,
    size: u64,
    sha: &str,
    mut progress: impl FnMut(u64),
) -> Result<String, Box<dyn std::error::Error>> {
    fs::create_dir_all(dir)?;
    let dest = dir.join(file);
    if dest.exists() {
        return Err("Model already exists. Rescan the model folder.".into());
    }
    let part = dir.join(format!("{file}.part"));
    let mut offset = part.metadata().map_or(0, |m| m.len());
    if offset > size {
        fs::remove_file(&part)?;
        offset = 0
    }
    if offset < size {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        let agent = ureq::config::Config::builder()
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_per_read(Some(Duration::from_secs(45)))
            .build()
            .new_agent();
        let mut req = agent.get(url);
        if offset > 0 {
            req = req.header("Range", format!("bytes={offset}-"))
        }
        let mut res = req.call()?;
        match res.status().as_u16() {
            200 => offset = 0,
            206 if res
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|s| s.starts_with(&format!("bytes {offset}-"))) => {}
            _ => return Err("Invalid HTTP range response".into()),
        }
        let mut output = File::options()
            .create(true)
            .write(true)
            .truncate(offset == 0)
            .append(offset > 0)
            .open(&part)?;
        let mut input = res.body_mut().as_reader();
        progress(offset);
        let mut buf = [0; 65536];
        let mut last = Instant::now();
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            offset += n as u64;
            if offset > size {
                return Err("Unexpected model size".into());
            }
            output.write_all(&buf[..n])?;
            if last.elapsed().as_millis() > 100 {
                progress(offset);
                last = Instant::now();
            }
        }
        output.sync_all()?;
    }
    if offset != size {
        return Err("Download interrupted. Retry to resume.".into());
    }
    let mut digest = Sha256::new();
    std::io::copy(&mut File::open(&part)?, &mut digest)?;
    if format!("{:x}", digest.finalize()) != sha {
        fs::remove_file(part)?;
        return Err("SHA-256 mismatch. Discarded invalid model.".into());
    }
    fs::rename(part, &dest)?;
    progress(size);
    Ok(dest.to_string_lossy().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resumes_and_verifies_before_rename() {
        use std::{
            io::{BufRead, BufReader},
            net::TcpListener,
        };
        let dir = tempfile::tempdir().unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model", server.local_addr().unwrap());
        let sender = std::thread::spawn(move || {
            let (mut client, _) = server.accept().unwrap();
            let headers = BufReader::new(&client)
                .lines()
                .map_while(Result::ok)
                .take_while(|line| !line.is_empty())
                .collect::<Vec<_>>();
            assert!(headers
                .iter()
                .any(|line| line.to_lowercase() == "range: bytes=3-"));
            client.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 3-5/6\r\nContent-Length: 3\r\n\r\ndef").unwrap();
        });
        let hash = format!("{:x}", Sha256::digest(b"abcdef"));
        let part = dir.path().join("test.part");
        fs::write(&part, b"abc").unwrap();
        let path = fetch(&url, dir.path(), "test", 6, &hash, |_| {}).unwrap();
        sender.join().unwrap();
        assert_eq!(fs::read(path).unwrap(), b"abcdef");
        fs::write(dir.path().join("bad.part"), b"abcdeg").unwrap();
        assert!(fetch(&url, dir.path(), "bad", 6, &hash, |_| {}).is_err());
        assert!(!dir.path().join("bad").exists());
        assert!(!dir.path().join("bad.part").exists());
    }
}
