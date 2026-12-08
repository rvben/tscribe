use crate::error::{Error, Result};
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::io::{ErrorKind, Read as _, Write as _};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Model {
    pub name: &'static str,
    pub size_mb: u32,
    pub url: &'static str,
    pub sha256: &'static str,
    pub multilingual: bool,
}

pub const REGISTRY: &[Model] = &[
    Model {
        name: "tiny.en",
        size_mb: 75,
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.en.bin",
        sha256: "921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f",
        multilingual: false,
    },
    Model {
        name: "base.en",
        size_mb: 142,
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en.bin",
        sha256: "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002",
        multilingual: false,
    },
    Model {
        name: "small.en",
        size_mb: 466,
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en.bin",
        sha256: "c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d",
        multilingual: false,
    },
    Model {
        name: "medium.en",
        size_mb: 1500,
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium.en.bin",
        sha256: "cc37e93478338ec7700281a7ac30a10128929eb8f427dda2e865faa8f6da4356",
        multilingual: false,
    },
    Model {
        name: "small",
        size_mb: 466,
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin",
        sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        multilingual: true,
    },
    Model {
        name: "large-v3-turbo",
        size_mb: 1550,
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin",
        sha256: "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
        multilingual: true,
    },
    Model {
        name: "large-v3",
        size_mb: 2900,
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3.bin",
        sha256: "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2",
        multilingual: true,
    },
];

/// Every model name in registry order, for help text and the schema.
pub fn names() -> Vec<&'static str> {
    REGISTRY.iter().map(|m| m.name).collect()
}

pub fn lookup(name: &str) -> Option<&'static Model> {
    REGISTRY.iter().find(|m| m.name == name)
}

/// Error message listing every model name, for when the user passes an
/// unknown `-m`. Kept in one place so `run` and `models download` agree.
pub fn unknown_model_message(name: &str) -> String {
    let available = names().join(", ");
    format!("unknown model: {name} (available: {available})")
}

pub fn model_filename(name: &str) -> String {
    format!("ggml-{name}.bin")
}

pub fn model_path(model_dir: &Path, name: &str) -> PathBuf {
    model_dir.join(model_filename(name))
}

/// Compute SHA256 of the file as lowercase hex.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0; 8192];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => hasher.update(&buffer[..read]),
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Verify that the file at `path` matches the model's expected SHA256.
pub fn verify(model: &Model, path: &Path) -> Result<()> {
    let actual = sha256_file(path)?;
    if actual.eq_ignore_ascii_case(model.sha256) {
        Ok(())
    } else {
        Err(Error::ModelDownload(format!(
            "checksum mismatch for {}: expected {}, got {}",
            model.name, model.sha256, actual
        )))
    }
}

async fn verify_async(model: &Model, path: &Path) -> Result<()> {
    let model = model.clone();
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || verify(&model, &path))
        .await
        .map_err(|error| Error::ModelDownload(format!("checksum task: {error}")))?
}

/// Download a model to its target path with progress callbacks.
/// Verifies SHA256 after download, then atomically persists a unique temporary file.
pub async fn download<F>(model: &Model, model_dir: &Path, on_progress: F) -> Result<PathBuf>
where
    F: Fn(u64, Option<u64>) + Send + Sync,
{
    std::fs::create_dir_all(model_dir)?;
    let dest = model_path(model_dir, model.name);
    let mut file = tempfile::NamedTempFile::new_in(model_dir)?;

    // Use the bundled roots on every platform for model downloads.
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let tls = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let client = reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .timeout(std::time::Duration::from_secs(60 * 60))
        .build()
        .map_err(|e| Error::ModelDownload(e.to_string()))?;

    let resp = client
        .get(model.url)
        .send()
        .await
        .map_err(|e| Error::ModelDownload(e.to_string()))?;

    if !resp.status().is_success() {
        return Err(Error::ModelDownload(format!(
            "HTTP {} from {}",
            resp.status(),
            model.url
        )));
    }

    let total = resp.content_length();
    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| Error::ModelDownload(e.to_string()))?;
        file.write_all(&chunk)?;
        downloaded += chunk.len() as u64;
        on_progress(downloaded, total);
    }
    file.as_file().sync_all()?;

    // Keep the temporary file owned by this future so cancellation removes it.
    // Hashing can take seconds for a large model; keep it off the async runtime.
    verify_async(model, file.path()).await?;
    file.persist(&dest)
        .map_err(|error| Error::Io(error.error))?;
    Ok(dest)
}

/// Ensure model is present. Returns the path. Calls `on_progress` for each chunk
/// during download, or never if cached.
pub async fn ensure<F>(model: &Model, model_dir: &Path, on_progress: F) -> Result<PathBuf>
where
    F: Fn(u64, Option<u64>) + Send + Sync,
{
    let dest = model_path(model_dir, model.name);
    if dest.exists() {
        // Verify cached file; on mismatch, re-download.
        if verify_async(model, &dest).await.is_ok() {
            return Ok(dest);
        }
        std::fs::remove_file(&dest)?;
    }
    download(model, model_dir, on_progress).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_finds_known_models() {
        assert!(lookup("small.en").is_some());
        assert!(lookup("large-v3").is_some());
        assert!(lookup("large-v3-turbo").is_some());
        assert!(lookup("nonsense").is_none());
    }

    #[test]
    fn filename_format() {
        assert_eq!(model_filename("small.en"), "ggml-small.en.bin");
    }

    #[test]
    fn sha256_file_matches_known_value() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hello.txt");
        let mut f = std::fs::File::create(&p).unwrap();
        f.write_all(b"hello").unwrap();
        // sha256("hello") = 2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824
        assert_eq!(
            sha256_file(&p).unwrap(),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }
}
