//! Abstraction over *how* the generated site files are published.
//!
//! The generated files are static files of the site, laid out below the site
//! root exactly as they are requested:
//!
//! * `data/...` — the public export data set (`index.txt` plus one
//!   `Export{cat}.json` per category),
//! * `locale/...` — the game language tables (`lang.<id>.json`).
//!
//! Two implementations are provided:
//!
//! * [`LocalPublisher`] writes them below a site root on disk, which the backend
//!   serves at the same `/data/...` and `/locale/...` addresses.
//! * [`OssPublisher`] uploads them to an Aliyun OSS bucket below the very same
//!   paths (via `opendal`).

use async_trait::async_trait;
use std::path::Path;
use std::path::PathBuf;
use thiserror::Error;

mod local;
mod oss;

pub use local::LocalPublisher;
pub use oss::OssPublisher;

/// Sub-directory of a site root holding the public export data set.
pub const DATA_DIR: &str = "data";

/// Sub-directory of a site root holding the game language tables.
pub const LOCALE_DIR: &str = "locale";

/// The export data directory below `site_root`.
pub fn data_dir_under<P: AsRef<Path>>(site_root: P) -> PathBuf {
    site_root.as_ref().join(DATA_DIR)
}

/// The language table directory below `site_root`.
pub fn locale_dir_under<P: AsRef<Path>>(site_root: P) -> PathBuf {
    site_root.as_ref().join(LOCALE_DIR)
}

/// Site-relative path of the export data index (`data/index.txt`).
pub fn index_file_path() -> String {
    format!("{DATA_DIR}/index.txt")
}

/// Errors returned while publishing.
#[derive(Debug, Error)]
pub enum PublishError {
    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error("oss error: {0}")]
    Oss(String),
}

pub type Result<T> = std::result::Result<T, PublishError>;

/// A single generated site file.
#[derive(Debug, Clone)]
pub struct DataFile {
    /// Path relative to the site root, e.g. `data/ExportWeapons.json!00_ab12`
    /// or `locale/lang.intl_en.json`.
    pub name: String,
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
    /// `Cache-Control` header, when it should not be cached.
    pub cache_control: Option<&'static str>,
}

impl DataFile {
    /// A JSON resource file.
    pub fn json(name: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            name: name.into(),
            bytes,
            content_type: "application/json",
            cache_control: None,
        }
    }

    /// A plain text file that should never be cached (e.g. `index.txt`).
    pub fn text(name: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            name: name.into(),
            bytes,
            content_type: "text/plain",
            cache_control: Some("no-cache"),
        }
    }
}

/// The whole set of generated site files.
#[derive(Debug, Clone)]
pub struct DataBundle {
    /// Content of `data/index.txt`: the newline separated list of file names
    /// (relative to `data/`).
    pub index: String,
    /// The generated files, each with its path relative to the site root.
    pub files: Vec<DataFile>,
}

/// Publishes the generated site files.
#[async_trait]
pub trait DataPublisher: Send + Sync {
    async fn publish(&self, bundle: &DataBundle) -> Result<()>;
}
