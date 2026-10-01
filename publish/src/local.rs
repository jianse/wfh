use std::path::Path;
use std::path::PathBuf;

use async_trait::async_trait;

use crate::DataBundle;
use crate::DataPublisher;
use crate::Result;

/// Writes the data set into a local directory.
///
/// The backend serves this directory at `/data/...`, so the embedded and
/// self-hosted deployments keep the same interface addresses.
pub struct LocalPublisher {
    root: PathBuf,
}

impl LocalPublisher {
    pub fn new<P: AsRef<Path>>(root: P) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
        }
    }

    /// The directory the data set is written to.
    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[async_trait]
impl DataPublisher for LocalPublisher {
    async fn publish(&self, bundle: &DataBundle) -> Result<()> {
        std::fs::create_dir_all(&self.root)?;
        std::fs::write(self.root.join("index.txt"), bundle.index.as_bytes())?;

        for file in &bundle.files {
            let path = self.root.join(&file.name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, &file.bytes)?;
        }

        tracing::info!(
            "published {} data files to {}",
            bundle.files.len(),
            self.root.display()
        );
        Ok(())
    }
}
