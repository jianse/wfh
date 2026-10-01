use async_trait::async_trait;
use opendal::Operator;
use opendal::services::Oss;

use crate::DataBundle;
use crate::DataPublisher;
use crate::PublishError;
use crate::Result;

/// Uploads the data set to an Aliyun OSS bucket (via `opendal`).
pub struct OssPublisher {
    op: Operator,
    root: String,
}

impl OssPublisher {
    pub fn new(
        endpoint: &str,
        bucket: &str,
        access_key_id: &str,
        access_key_secret: &str,
        root: &str,
    ) -> Result<Self> {
        let builder = Oss::default()
            .endpoint(endpoint)
            .bucket(bucket)
            .access_key_id(access_key_id)
            .access_key_secret(access_key_secret);

        let op = Operator::new(builder).map_err(|e| PublishError::Oss(e.to_string()))?;

        Ok(Self {
            op,
            root: root.trim_matches('/').to_owned(),
        })
    }

    fn path(&self, name: &str) -> String {
        if self.root.is_empty() {
            name.to_owned()
        } else {
            format!("{}/{}", self.root, name)
        }
    }
}

#[async_trait]
impl DataPublisher for OssPublisher {
    async fn publish(&self, bundle: &DataBundle) -> Result<()> {
        let index_path = self.path("index.txt");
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

        tracing::info!("published {} data files to oss", bundle.files.len());
        Ok(())
    }
}
