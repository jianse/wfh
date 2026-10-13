use std::path::Path;
use std::path::PathBuf;

use async_trait::async_trait;

use crate::DataBundle;
use crate::DataPublisher;
use crate::Result;
use crate::data_dir_under;
use crate::index_file_path;
use crate::locale_dir_under;

/// Writes the generated site files below a site root on disk.
///
/// They are static files: put them where the rest of the site's static files
/// live and they are reachable at `/data/...` and `/locale/...`, whether that
/// site root is served by the backend, by the Vite dev server or by any other
/// web server.
pub struct LocalPublisher {
    site_root: PathBuf,
}

impl LocalPublisher {
    pub fn new<P: AsRef<Path>>(site_root: P) -> Self {
        Self {
            site_root: site_root.as_ref().to_path_buf(),
        }
    }

    /// The site root the files are written below.
    pub fn site_root(&self) -> &Path {
        &self.site_root
    }

    /// The directory the export data set is written to (`<site root>/data`).
    pub fn data_dir(&self) -> PathBuf {
        data_dir_under(&self.site_root)
    }

    /// The directory the game language tables are written to
    /// (`<site root>/locale`).
    pub fn locale_dir(&self) -> PathBuf {
        locale_dir_under(&self.site_root)
    }

    /// On-disk path of a file of the bundle, given its site-relative name.
    fn path_of(&self, name: &str) -> PathBuf {
        self.site_root.join(name)
    }
}

#[async_trait]
impl DataPublisher for LocalPublisher {
    async fn publish(&self, bundle: &DataBundle) -> Result<()> {
        let index_path = self.path_of(&index_file_path());
        if let Some(parent) = index_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&index_path, bundle.index.as_bytes())?;

        for file in &bundle.files {
            let path = self.path_of(&file.name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, &file.bytes)?;
        }

        tracing::info!(
            "published {} site files to {}",
            bundle.files.len(),
            self.site_root.display()
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DataFile;

    /// The generated files always land at the very paths they are requested at,
    /// whatever the site root is.
    #[tokio::test]
    async fn files_land_at_their_site_relative_paths() {
        let publisher = LocalPublisher::new("ui/public");
        assert_eq!(publisher.data_dir(), PathBuf::from("ui/public/data"));
        assert_eq!(publisher.locale_dir(), PathBuf::from("ui/public/locale"));

        let site_root = std::env::temp_dir().join("wf_api_local_publisher_test");
        let _ = std::fs::remove_dir_all(&site_root);

        let publisher = LocalPublisher::new(&site_root);
        let bundle = DataBundle {
            index: "ExportWeapons.json!00_ab\n".to_owned(),
            files: vec![
                DataFile::json("data/ExportWeapons.json!00_ab", b"[]".to_vec()),
                DataFile::json("locale/lang.intl_en.json", b"{}".to_vec()),
            ],
        };
        publisher.publish(&bundle).await.unwrap();

        assert_eq!(
            std::fs::read_to_string(site_root.join("data/index.txt")).unwrap(),
            "ExportWeapons.json!00_ab\n"
        );
        assert!(site_root.join("data/ExportWeapons.json!00_ab").is_file());
        assert!(site_root.join("locale/lang.intl_en.json").is_file());

        std::fs::remove_dir_all(&site_root).unwrap();
    }
}
