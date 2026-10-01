//! Abstraction over *how* the generated frontend data set is published.
//!
//! Three implementations are provided:
//!
//! * [`DevPublisher`] writes the data set into the Vite public directory
//!   (`ui/public/data`) for local development.
//! * [`LocalPublisher`] writes the data set to a local directory; the backend
//!   serves it at the same `/data/...` paths for the embedded / self-hosted UI.
//! * [`OssPublisher`] uploads the data set to an Aliyun OSS bucket (via
//!   `opendal`), for OSS deployments.

use async_trait::async_trait;
use thiserror::Error;

mod dev;
mod local;
mod oss;

pub use dev::DevPublisher;
pub use local::LocalPublisher;
pub use oss::OssPublisher;

/// Errors returned while publishing.
#[derive(Debug, Error)]
pub enum PublishError {
    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error("oss error: {0}")]
    Oss(String),
}

pub type Result<T> = std::result::Result<T, PublishError>;

/// A single file of the data set.
#[derive(Debug, Clone)]
pub struct DataFile {
    /// Path relative to the data root, e.g. `ExportWeapons_zh.json!00_ab12`.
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

/// The whole data set published by the backend.
#[derive(Debug, Clone)]
pub struct DataBundle {
    /// Content of `index.txt`: the newline separated list of file names.
    pub index: String,
    /// The resource files referenced by the index.
    pub files: Vec<DataFile>,
}

/// Publishes the generated data set.
#[async_trait]
pub trait DataPublisher: Send + Sync {
    async fn publish(&self, bundle: &DataBundle) -> Result<()>;
}
