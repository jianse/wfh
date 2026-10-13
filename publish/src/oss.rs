use async_trait::async_trait;
use opendal::Operator;
use opendal::services::Oss;

use crate::DataBundle;
use crate::DataPublisher;
use crate::PublishError;
use crate::Result;

/// Uploads the generated site files to an Aliyun OSS bucket (via `opendal`).
///
/// `site_root` is the bucket prefix the site itself is served from, so the
/// objects line up with the addresses the UI requests (`data/...` for the export
/// data set, `locale/...` for the game language tables). An empty `site_root`
/// means the bucket root.
pub struct OssPublisher {
    op: Operator,
    site_root: String,
}

impl OssPublisher {
    pub fn new(
        endpoint: &str,
        bucket: &str,
        access_key_id: &str,
        access_key_secret: &str,
        site_root: &str,
    ) -> Result<Self> {
        let builder = Oss::default()
            .endpoint(endpoint)
            .bucket(bucket)
            .access_key_id(access_key_id)
            .access_key_secret(access_key_secret);

        let op = Operator::new(builder).map_err(|e| PublishError::Oss(e.to_string()))?;

        Ok(Self {
            op,
            site_root: site_root.trim_matches('/').to_owned(),
        })
    }

    /// Object key of a file, given its site-relative path.
    fn path(&self, name: &str) -> String {
        if self.site_root.is_empty() {
            name.to_owned()
        } else {
            format!("{}/{name}", self.site_root)
        }
    }
}

#[async_trait]
impl DataPublisher for OssPublisher {
    async fn publish(&self, bundle: &DataBundle) -> Result<()> {
        let index_path = self.path(&crate::index_file_path());
        self.op
            .write_with(&index_path, bundle.index.clone().into_bytes())
            .content_type("text/plain")
            .cache_control("no-cache")
            .await
            .map_err(|e| PublishError::Oss(e.to_string()))?;

        for file in &bundle.files {
            let path = self.path(&file.name);
            let mut write = self
                .op
                .write_with(&path, file.bytes.clone())
                .content_type(file.content_type);
            if let Some(cache_control) = file.cache_control {
                write = write.cache_control(cache_control);
            }
            write.await.map_err(|e| PublishError::Oss(e.to_string()))?;
        }

        tracing::info!("published {} site files to oss", bundle.files.len());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn publisher(site_root: &str) -> OssPublisher {
        OssPublisher::new(
            "https://oss-cn-hongkong.aliyuncs.com",
            "bucket",
            "key",
            "secret",
            site_root,
        )
        .unwrap()
    }

    /// Objects keep the site-relative paths, so the bucket layout matches a local
    /// site root exactly.
    #[test]
    fn keys_keep_the_site_relative_paths() {
        assert_eq!(
            publisher("").path("data/ExportWeapons.json"),
            "data/ExportWeapons.json"
        );
        assert_eq!(
            publisher("").path("locale/lang.cn_zh.json"),
            "locale/lang.cn_zh.json"
        );

        assert_eq!(
            publisher("wfh-site").path("data/index.txt"),
            "wfh-site/data/index.txt"
        );

        // a prefix written with slashes is normalised
        assert_eq!(
            publisher("/wfh-site/").path("locale/lang.intl_en.json"),
            "wfh-site/locale/lang.intl_en.json"
        );
    }
}
