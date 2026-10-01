use std::path::Path;
use std::path::PathBuf;

use async_trait::async_trait;

use crate::DataBundle;
use crate::DataPublisher;
use crate::LocalPublisher;
use crate::Result;

/// Writes the data set into the Vite public directory (`ui/public/data`), so the
/// dev server serves it at `/data/...` without the backend.
pub struct DevPublisher {
    inner: LocalPublisher,
}

impl DevPublisher {
    pub fn new<P: AsRef<Path>>(root: P) -> Self {
        Self {
            inner: LocalPublisher::new(root),
        }
    }

    /// The default dev output directory: `ui/public/data`.
    pub fn default_dir() -> PathBuf {
        PathBuf::from("ui/public/data")
    }
}

impl Default for DevPublisher {
    fn default() -> Self {
        Self::new(Self::default_dir())
    }
}

#[async_trait]
impl DataPublisher for DevPublisher {
    async fn publish(&self, bundle: &DataBundle) -> Result<()> {
        tracing::info!(
            "dev publisher writing data set to {}",
            self.inner.root().display()
        );
        self.inner.publish(bundle).await
    }
}
