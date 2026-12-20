use std::time::Duration;

use async_trait::async_trait;

use super::Job;
use super::JobType;
use crate::AppState;
use crate::api::BizResult;

/// How often the language table is refreshed from the CDN.
const SYNC_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Periodically rebuilds every game language table (`data/lang.<id>.json`) from
/// the game resources on the CDN.
pub struct LangSyncJob {
    state: AppState,
}

#[async_trait]
impl Job for LangSyncJob {
    fn name(&self) -> &'static str {
        "lang_sync"
    }

    fn job_type(&self) -> JobType {
        JobType::Periodic
    }

    async fn job_body(&self) -> BizResult<Option<Duration>> {
        // every supported game language (WeGame Chinese, international Chinese,
        // international English), so the frontend language picker has all three
        let synced = self.state.deps.generate_all_languages().await?;
        tracing::info!(
            "synced language tables: {:?}",
            synced
                .iter()
                .map(|(lang, count)| (lang.id(), *count))
                .collect::<Vec<_>>()
        );

        // Keep the published language files in sync with the frontend i18n.
        // Propagate failures so the scheduler retries the job with backoff.
        crate::data::publish_frontend_data(&self.state).await?;

        Ok(Some(SYNC_INTERVAL))
    }
}

impl LangSyncJob {
    pub(super) fn new(state: AppState) -> Self {
        Self { state }
    }

    pub(super) fn boxed(self) -> Box<dyn Job + Send + Sync> {
        Box::new(self)
    }
}
