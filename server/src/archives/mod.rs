use anyhow::Result;
use async_trait::async_trait;
use std::path::Path;
use tokio::io::{AsyncRead, AsyncSeek};

pub(crate) mod bridge;
pub(crate) mod cache;
pub(crate) mod rar;
pub(crate) mod sevenz;
pub(crate) mod tar;
pub(crate) mod tgz;
pub(crate) mod zip;

/// Represents a file inside an archive
#[derive(Debug, Clone)]
pub(crate) struct ArchiveEntry {
    pub path: String, // Internal path in archive
    pub size: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone)]
pub struct ArchiveSession {
    pub path: std::path::PathBuf,
    pub selected_file: Option<String>,
    pub created: std::time::Instant,
    pub last_accessed: std::time::Instant,
    pub is_temp: bool,
}

/// Configuration for archive caching behavior
#[derive(Debug, Clone)]
pub(crate) struct CacheConfig {
    /// Directory where cache files should be written
    pub cache_dir: Option<std::path::PathBuf>,
    /// Maximum cache size in bytes (0 = disabled)
    pub _cache_size: u64,
}

impl CacheConfig {
    /// Get the cache directory, falling back to system temp if not configured
    pub(crate) fn get_dir_or_temp(&self) -> std::path::PathBuf {
        self.cache_dir.clone().unwrap_or_else(std::env::temp_dir)
    }
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            cache_dir: None,
            _cache_size: 10 * 1024 * 1024 * 1024, // 10GB default
        }
    }
}

/// Helper to identify if a path is a supported archive
pub(crate) fn is_archive(path: &Path) -> bool {
    if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
        let ext = ext.to_lowercase();
        // Check compound extension for .tar.gz
        if ext == "gz"
            && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            && stem.to_lowercase().ends_with(".tar")
        {
            return true;
        }
        return matches!(ext.as_str(), "zip" | "rar" | "7z" | "tar" | "tgz");
    }
    false
}

/// Helper to identify if a path is a split archive part (e.g. .part01.rar)
/// Returns (`base_name`, `part_number`) if it is.
#[expect(dead_code, reason = "Stub for upcoming split-archive detection")]
pub(crate) fn is_split_archive_part(path: &Path) -> Option<(String, u32)> {
    if let Some(_file_name) = path.file_stem().and_then(|s| s.to_str()) {
        // Regex-like check for .partXXX or .rXX
        // Simple heuristic: ends with .part\d+
        // TODO: Implement robust split detection
    }
    None
}

/// Trait combining `AsyncRead`, `AsyncSeek`, Send, Sync, and Unpin for trait objects
pub(crate) trait AsyncSeekableReader: AsyncRead + AsyncSeek + Unpin + Send {}
impl<T: AsyncRead + AsyncSeek + Unpin + Send> AsyncSeekableReader for T {}

/// Trait for Archive implementations
#[async_trait]
pub(crate) trait ArchiveReader: Send + Sync {
    /// List all files in the archive
    async fn list_files(&self) -> Result<Vec<ArchiveEntry>>;

    /// Open a stream for a specific file inside the archive
    async fn open_file(&self, path: &str) -> Result<Box<dyn AsyncSeekableReader>>;
}

pub(crate) async fn get_archive_reader(path: &Path) -> Result<Box<dyn ArchiveReader>> {
    get_archive_reader_with_config(path, CacheConfig::default()).await
}

/// Create an archive reader with custom cache configuration
#[expect(
    clippy::unused_async,
    reason = "Async signature kept for factory symmetry with async archive readers"
)]
pub(crate) async fn get_archive_reader_with_config(
    path: &Path,
    cache_config: CacheConfig,
) -> Result<Box<dyn ArchiveReader>> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase);
    let is_tar_gz = ext.as_deref() == Some("gz")
        && path
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|stem| {
                Path::new(stem)
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("tar"))
            });

    if ext.as_deref() == Some("zip") {
        tracing::info!("Archive detected: ZIP at {:?}", path);
        Ok(Box::new(zip::ZipHandler::new(path.to_path_buf())))
    } else if ext.as_deref() == Some("rar") {
        tracing::info!(
            "Archive detected: RAR at {:?}, cache_dir={:?}",
            path,
            cache_config.cache_dir
        );
        Ok(Box::new(rar::RarHandler::new_with_config(
            path.to_path_buf(),
            cache_config,
        )))
    } else if ext.as_deref() == Some("7z") {
        tracing::info!(
            "Archive detected: 7z at {:?}, cache_dir={:?}",
            path,
            cache_config.cache_dir
        );
        Ok(Box::new(sevenz::SevenZHandler::new_with_config(
            path.to_path_buf(),
            cache_config,
        )))
    } else if ext.as_deref() == Some("tar") {
        tracing::info!("Archive detected: TAR at {:?}", path);
        Ok(Box::new(tar::TarHandler::new(path.to_path_buf()))) // TODO: Async Tar
    } else if is_tar_gz || ext.as_deref() == Some("tgz") {
        tracing::info!("Archive detected: TGZ at {:?}", path);
        Ok(Box::new(tgz::TgzHandler::new(path.to_path_buf()))) // TODO: Async Tgz
    } else {
        tracing::info!("Normal file detected (not an archive): {:?}", path);
        Err(anyhow::anyhow!(
            "Unsupported archive type: {:?}",
            path.extension()
        ))
    }
}

pub(crate) fn get_archive_reader_from_stream(
    reader: Box<dyn AsyncSeekableReader>,
    extension: &str,
) -> Result<Box<dyn ArchiveReader>> {
    let ext = extension.to_lowercase();
    if ext == "zip" {
        Ok(Box::new(zip::ZipHandler::new_with_reader(reader)))
    } else if ext == "7z" {
        Ok(Box::new(sevenz::SevenZHandler::new_with_reader(reader)))
    } else {
        Err(anyhow::anyhow!(
            "Unsupported archive type for streaming: .{ext}"
        ))
    }
}
