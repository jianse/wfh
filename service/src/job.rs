//! Background jobs

use crate::AppState;
use crate::api::BizError;
use crate::api::BizResult;
use crate::api::world_state::clean_world_state_before;
use crate::api::world_state::get_nearest_expiry;
use crate::api::world_state::get_nearest_expiry_from_db;
use crate::api::world_state::wf_world_state;
use crate::job::bounty_cycle_job::BountyCycleJob;

use async_trait::async_trait;
use chrono::Local;
use chrono::TimeDelta;
use chrono::Utc;
use futures_util::FutureExt;
use raw_world_state_job::RawWorldStateJob;
use settings::JobRetryPolicy;
use settings::JobSettings;
use std::any::Any;
use std::cmp;
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::watch;
use tokio::time::timeout;
use tracing::error;
use tracing::info;
use tracing::trace;

mod bounty_cycle_job;
mod lang_sync_job;
mod plugin_job;
mod raw_world_state_job;
pub mod server_cert_job;

type BoxJob = Box<dyn Job + Send + Sync>;

pub struct JobRegistry<S> {
    jobs: HashMap<String, (JobConf, BoxJob)>,
    // state: AppState,
    signal: S,
    // broadcast: tokio::sync::broadcast::Sender<()>,
}
impl<S> JobRegistry<S>
where
    S: Future<Output = ()> + Send + 'static,
{
    pub fn new(state: AppState, signal: S) -> crate::error::Result<Self> {
        let mut jobs = HashMap::new();

        for job in [
            WgWorldStateJob::new(state.clone()).boxed(),
            RawWorldStateJob::new(state.clone()).boxed(),
            BountyCycleJob::new(state.clone()).boxed(),
            lang_sync_job::LangSyncJob::new(state.clone()).boxed(),
            server_cert_job::ServerCertJob::new(state.clone()).boxed(),
        ] {
            register_job(&mut jobs, &state.settings.job, job)?;
        }

        for (name, spec) in &state.settings.job.plugins {
            ensure_job_name_available(&jobs, name)?;
            plugin_job::validate(name, spec).map_err(crate::error::Error::JobConfig)?;
            let job: BoxJob = Box::new(plugin_job::PluginJob::new(name.clone(), spec.clone()));
            let conf = job_conf_for(name, &state.settings.job);
            jobs.insert(name.clone(), (conf, job));
        }

        info!("registered jobs: {:?}", jobs.keys().collect::<Vec<_>>());
        Ok(JobRegistry { jobs, signal })
    }

    pub async fn start(self) {
        let Self { jobs, signal, .. } = self;
        let (signal_tx, signal_rx) = watch::channel(());
        // let
        tokio::spawn(async move {
            // pin!(signal);
            signal.await;
            trace!("job registry received graceful shutdown signal");
            drop(signal_rx);
        });
        for (_, (conf, job)) in jobs {
            // skip disabled jobs
            if !conf.enabled {
                continue;
            }

            info!("starting job: {}", job.name());

            let tx = signal_tx.clone();
            tokio::spawn(async move {
                run_job(conf, job, tx).await;
            });
        }
    }
}

fn register_job(
    jobs: &mut HashMap<String, (JobConf, BoxJob)>,
    settings: &JobSettings,
    job: BoxJob,
) -> crate::error::Result<()> {
    let name = job.name().to_owned();
    ensure_job_name_available(jobs, &name)?;
    let conf = job_conf_for(&name, settings);
    jobs.insert(name, (conf, job));
    Ok(())
}

fn ensure_job_name_available(
    jobs: &HashMap<String, (JobConf, BoxJob)>,
    name: &str,
) -> crate::error::Result<()> {
    if name.trim().is_empty() {
        return Err(crate::error::Error::JobConfig(
            "job name must not be empty".to_owned(),
        ));
    }
    if jobs.contains_key(name) {
        return Err(crate::error::Error::JobConfig(format!(
            "job name \"{name}\" is registered more than once"
        )));
    }
    Ok(())
}

async fn run_job(conf: JobConf, job: BoxJob, tx: watch::Sender<()>) {
    let mut dur = match AssertUnwindSafe(job.bootstrap_run_duration())
        .catch_unwind()
        .await
    {
        Ok(duration) => duration,
        Err(payload) => {
            error!(
                "job {} panicked during bootstrap: {}; marking it failed",
                job.name(),
                panic_message(payload)
            );
            info!("job {} stopped", job.name());
            return;
        }
    };
    match job.job_type() {
        JobType::Periodic => {
            let mut retry_count = 0;

            loop {
                tokio::select! {
                    _ = tokio::time::sleep(dur) =>  (),
                    _ = tx.closed() => {
                        trace!("received signal");
                        break;
                    },
                }
                match run_job_attempt(&conf, &job).await {
                    Ok(expect_dur) => {
                        if let Some(d) = expect_dur {
                            info!(
                                "{} job expected duration to next run is: {} secs",
                                job.name(),
                                d.as_secs()
                            );

                            dur = cmp::max(d, Duration::from_secs(conf.interval_secs));
                        } else {
                            info!(
                                "{} job not provide an expected duration to next run use default value: {} secs",
                                job.name(),
                                conf.interval_secs
                            );
                            dur = Duration::from_secs(conf.interval_secs);
                        }
                        retry_count = 0;
                    }
                    Err(e) => {
                        error!("run job failed: {e}");
                        match next_retry_delay(&conf, &mut retry_count) {
                            Some(delay) => {
                                dur = delay;
                                error!(
                                    "job {} failed, retry {}/{} scheduled after {} secs",
                                    job.name(),
                                    retry_count,
                                    conf.max_retries,
                                    dur.as_secs()
                                );
                            }
                            None => {
                                error!(
                                    "job {} exhausted its retry budget ({} retries); marking it failed and stopping",
                                    job.name(),
                                    conf.max_retries
                                );
                                break;
                            }
                        }
                    }
                };
                info!(
                    "next run will start at {}, after {} secs",
                    Local::now() + dur,
                    dur.as_secs()
                )
            }
        }
        JobType::OneTime => {
            // we do not have onetime job now!
            unimplemented!("one time job")
        }
    }

    info!("job {} stopped", job.name())
}

async fn run_job_attempt(conf: &JobConf, job: &BoxJob) -> Result<Option<Duration>, JobError> {
    let job_name = job.name().to_owned();
    match AssertUnwindSafe(with_timeout(conf, job))
        .catch_unwind()
        .await
    {
        Ok(result) => result,
        Err(payload) => Err(JobError::Panicked(job_name, panic_message(payload))),
    }
}

fn panic_message(payload: Box<dyn Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

/// Reserve one retry from the job's budget and return its delay.
///
/// `retries_used` counts retries scheduled since the last successful run. When
/// it reaches `max_retries`, the budget is exhausted and the job must stop.
fn next_retry_delay(conf: &JobConf, retries_used: &mut u32) -> Option<Duration> {
    if *retries_used >= conf.max_retries {
        return None;
    }
    *retries_used += 1;
    Some(calc_dur(conf, *retries_used))
}

fn calc_dur(conf: &JobConf, retry: u32) -> Duration {
    let base = conf.interval_secs;
    // A retry must never wait less than one normal interval, even if the
    // configured backoff limit is smaller.
    let max_backoff_secs = conf.max_backoff_secs.max(base);
    let delay_secs = match conf.retry_policy {
        JobRetryPolicy::Fixed => base,
        JobRetryPolicy::Linear => base.saturating_add(base.saturating_mul(retry as u64)),
        JobRetryPolicy::Exponential => {
            // `1 << 63` is the largest shift that fits in u64. Any larger
            // retry count is clamped here and then by `max_backoff_secs`.
            let multiplier = 1_u64 << retry.min(63);
            base.saturating_mul(multiplier)
        }
    };
    Duration::from_secs(delay_secs.min(max_backoff_secs))
}

#[derive(Debug, Error)]
pub enum JobError {
    #[error("job \"{0}\" timeout")]
    Timeout(String),
    #[error("job \"{0}\" biz error: {1}")]
    Biz(String, BizError),
    #[error("job \"{0}\" panicked: {1}")]
    Panicked(String, String),
}

async fn with_timeout(conf: &JobConf, job: &BoxJob) -> Result<Option<Duration>, JobError> {
    let job_name = job.name().to_owned();
    timeout(Duration::from_secs(conf.timeout_secs), job.job_body())
        .await
        .map_err(|_e| JobError::Timeout(job_name.clone()))?
        .map_err(|e| JobError::Biz(job_name, e))
}

#[allow(unused)]
pub enum JobType {
    Periodic,
    OneTime,
}

#[async_trait]
pub trait Job {
    /// job's name
    fn name(&self) -> &str;

    /// get bootstrap run duration
    /// default is zero means run bootstrap immediately
    async fn bootstrap_run_duration(&self) -> Duration {
        Duration::ZERO
    }

    /// job running type (periodic or one time)
    fn job_type(&self) -> JobType;

    /// job body
    ///
    /// `duration` is the duration between two runs
    async fn job_body(&self) -> BizResult<Option<Duration>>;
}

pub struct WgWorldStateJob {
    state: AppState,
}

#[async_trait]
impl Job for WgWorldStateJob {
    fn name(&self) -> &str {
        "wg_world_state"
    }

    async fn bootstrap_run_duration(&self) -> Duration {
        let d = get_nearest_expiry_from_db(self.state.clone())
            .await
            .ok()
            .and_then(|s| s);
        match d {
            Some(t) => (t - Utc::now()).to_std().unwrap_or(Duration::ZERO),
            None => Duration::ZERO,
        }
    }

    fn job_type(&self) -> JobType {
        JobType::Periodic
    }

    async fn job_body(&self) -> BizResult<Option<Duration>> {
        let res = wf_world_state(self.state.clone()).await?;

        // clean old world state
        clean_world_state_before(self.state.clone(), Utc::now() - TimeDelta::days(7)).await?;

        let nearest_expiry = get_nearest_expiry(&res);

        let expected_duration = match nearest_expiry {
            Some(next_time) => {
                info!("next expiry: {}", next_time.with_timezone(&Local));

                (next_time - Utc::now()).to_std().ok()
            }
            None => None,
        };
        Ok(expected_duration)
    }
}

impl WgWorldStateJob {
    fn new(state: AppState) -> Self {
        WgWorldStateJob { state }
    }

    fn boxed(self) -> Box<dyn Job + Send + Sync> {
        Box::new(self)
    }
}

struct JobConf {
    pub interval_secs: u64,
    pub retry_policy: JobRetryPolicy,
    pub max_retries: u32,
    pub timeout_secs: u64,
    pub max_backoff_secs: u64,
    pub enabled: bool,
}

fn job_conf_for(name: &str, settings: &JobSettings) -> JobConf {
    let JobSettings {
        interval_secs,
        retry_policy,
        max_retries,
        timeout_secs,
        max_backoff_secs,
        overrides,
        plugins: _,
    } = settings.clone();

    match overrides.get(name) {
        Some(o) => JobConf {
            interval_secs: o.interval_secs.unwrap_or(interval_secs),
            retry_policy: o.retry_policy.unwrap_or(retry_policy),
            max_retries: o.max_retries.unwrap_or(max_retries),
            timeout_secs: o.timeout_secs.unwrap_or(timeout_secs),
            max_backoff_secs: o.max_backoff_secs.unwrap_or(max_backoff_secs),
            enabled: o.enabled,
        },
        None => JobConf {
            interval_secs,
            retry_policy,
            max_retries,
            timeout_secs,
            max_backoff_secs,
            enabled: true,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;

    fn test_conf(
        retry_policy: JobRetryPolicy,
        interval_secs: u64,
        max_retries: u32,
        max_backoff_secs: u64,
    ) -> JobConf {
        JobConf {
            interval_secs,
            retry_policy,
            max_retries,
            timeout_secs: 1,
            max_backoff_secs,
            enabled: true,
        }
    }

    #[derive(Clone, Copy)]
    enum ScriptedOutcome {
        Fail,
        Succeed,
        Panic,
    }

    struct ScriptedJob {
        name: &'static str,
        attempts: Arc<AtomicUsize>,
        attempt_times: Arc<Mutex<Vec<tokio::time::Instant>>>,
        script: Mutex<VecDeque<ScriptedOutcome>>,
    }

    impl ScriptedJob {
        fn new(name: &'static str, script: Vec<ScriptedOutcome>) -> Self {
            Self {
                name,
                attempts: Arc::new(AtomicUsize::new(0)),
                attempt_times: Arc::new(Mutex::new(Vec::new())),
                script: Mutex::new(script.into()),
            }
        }
    }

    #[async_trait]
    impl Job for ScriptedJob {
        fn name(&self) -> &str {
            self.name
        }

        fn job_type(&self) -> JobType {
            JobType::Periodic
        }

        async fn job_body(&self) -> BizResult<Option<Duration>> {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            self.attempt_times
                .lock()
                .unwrap()
                .push(tokio::time::Instant::now());
            let outcome = {
                self.script
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or(ScriptedOutcome::Fail)
            };
            match outcome {
                ScriptedOutcome::Fail => Err(BizError::custom("scripted failure")),
                ScriptedOutcome::Succeed => Ok(Some(Duration::from_secs(5))),
                ScriptedOutcome::Panic => panic!("scripted panic"),
            }
        }
    }

    #[test]
    fn exponential_backoff_doubles_and_is_capped() {
        let conf = test_conf(JobRetryPolicy::Exponential, 10, 20, 100);

        assert_eq!(calc_dur(&conf, 1), Duration::from_secs(20));
        assert_eq!(calc_dur(&conf, 2), Duration::from_secs(40));
        assert_eq!(calc_dur(&conf, 3), Duration::from_secs(80));
        assert_eq!(calc_dur(&conf, 4), Duration::from_secs(100));
        assert_eq!(calc_dur(&conf, u32::MAX), Duration::from_secs(100));
    }

    #[test]
    fn fixed_and_linear_backoff_are_capped() {
        let fixed = test_conf(JobRetryPolicy::Fixed, 10, 5, 1000);
        assert_eq!(calc_dur(&fixed, 1), Duration::from_secs(10));
        assert_eq!(calc_dur(&fixed, 9), Duration::from_secs(10));

        let linear = test_conf(JobRetryPolicy::Linear, 10, 5, 35);
        assert_eq!(calc_dur(&linear, 0), Duration::from_secs(10));
        assert_eq!(calc_dur(&linear, 1), Duration::from_secs(20));
        assert_eq!(calc_dur(&linear, 2), Duration::from_secs(30));
        assert_eq!(calc_dur(&linear, 3), Duration::from_secs(35));
        assert_eq!(calc_dur(&linear, u32::MAX), Duration::from_secs(35));
    }

    #[test]
    fn backoff_limit_is_never_below_the_normal_interval() {
        let conf = test_conf(JobRetryPolicy::Exponential, 30, 5, 5);
        assert_eq!(calc_dur(&conf, 1), Duration::from_secs(30));
        assert_eq!(calc_dur(&conf, 5), Duration::from_secs(30));
    }

    #[test]
    fn large_retry_counts_saturate_instead_of_overflowing() {
        let exponential = test_conf(JobRetryPolicy::Exponential, u64::MAX, u32::MAX, u64::MAX);
        assert_eq!(
            calc_dur(&exponential, u32::MAX),
            Duration::from_secs(u64::MAX)
        );

        let linear = test_conf(JobRetryPolicy::Linear, u64::MAX, u32::MAX, u64::MAX);
        assert_eq!(calc_dur(&linear, u32::MAX), Duration::from_secs(u64::MAX));
    }

    #[test]
    fn retry_budget_allows_exactly_max_retries_attempts() {
        let conf = test_conf(JobRetryPolicy::Exponential, 10, 3, 1000);
        let mut retries_used = 0;
        let delays: Vec<_> =
            std::iter::from_fn(|| next_retry_delay(&conf, &mut retries_used)).collect();

        assert_eq!(
            delays,
            vec![
                Duration::from_secs(20),
                Duration::from_secs(40),
                Duration::from_secs(80)
            ]
        );
        assert_eq!(retries_used, 3);
        assert_eq!(next_retry_delay(&conf, &mut retries_used), None);
    }

    #[test]
    fn zero_retry_budget_schedules_no_retry() {
        let conf = test_conf(JobRetryPolicy::Exponential, 10, 0, 1000);
        let mut retries_used = 0;

        assert_eq!(next_retry_delay(&conf, &mut retries_used), None);
        assert_eq!(retries_used, 0);
    }

    #[test]
    fn registry_rejects_empty_and_duplicate_job_names() {
        let mut jobs = HashMap::new();
        let job: BoxJob = Box::new(ScriptedJob::new("builtin_job", vec![]));
        jobs.insert(
            "builtin_job".to_owned(),
            (test_conf(JobRetryPolicy::Exponential, 10, 1, 100), job),
        );

        assert!(ensure_job_name_available(&jobs, "builtin_job").is_err());
        assert!(ensure_job_name_available(&jobs, "  ").is_err());
        assert!(ensure_job_name_available(&jobs, "external_job").is_ok());
    }

    #[test]
    fn job_overrides_can_disable_and_tune_an_external_job() {
        let mut settings = JobSettings::default();
        settings.overrides.insert(
            "oss_https".to_owned(),
            settings::JobSettingOverrides {
                interval_secs: Some(300),
                max_backoff_secs: Some(21600),
                enabled: false,
                ..Default::default()
            },
        );

        let conf = job_conf_for("oss_https", &settings);

        assert!(!conf.enabled);
        assert_eq!(conf.interval_secs, 300);
        assert_eq!(conf.max_backoff_secs, 21600);
        assert!(matches!(conf.retry_policy, JobRetryPolicy::Exponential));
    }

    #[tokio::test(start_paused = true)]
    async fn run_job_stops_after_retry_budget_is_exhausted() {
        let conf = test_conf(JobRetryPolicy::Exponential, 10, 3, 1000);
        let job = ScriptedJob::new("always_fails", vec![ScriptedOutcome::Fail; 10]);
        let attempts = job.attempts.clone();
        let (tx, _rx) = watch::channel(());

        run_job(conf, Box::new(job), tx).await;

        // The initial attempt plus exactly three retries.
        assert_eq!(attempts.load(Ordering::SeqCst), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn successful_run_resets_the_retry_budget() {
        let conf = test_conf(JobRetryPolicy::Exponential, 10, 2, 1000);
        let job = ScriptedJob::new(
            "resets_on_success",
            vec![
                ScriptedOutcome::Fail,
                ScriptedOutcome::Succeed,
                ScriptedOutcome::Fail,
                ScriptedOutcome::Fail,
                ScriptedOutcome::Fail,
                ScriptedOutcome::Fail,
            ],
        );
        let attempts = job.attempts.clone();
        let (tx, _rx) = watch::channel(());

        run_job(conf, Box::new(job), tx).await;

        assert_eq!(attempts.load(Ordering::SeqCst), 5);
    }

    #[tokio::test(start_paused = true)]
    async fn successful_next_run_cannot_go_below_interval() {
        let conf = test_conf(JobRetryPolicy::Exponential, 300, 0, 1000);
        let job = ScriptedJob::new(
            "short_next_run",
            vec![
                ScriptedOutcome::Succeed,
                ScriptedOutcome::Succeed,
                ScriptedOutcome::Fail,
            ],
        );
        let attempt_times = job.attempt_times.clone();
        let (tx, _rx) = watch::channel(());

        run_job(conf, Box::new(job), tx).await;

        // ScriptedJob reports 5 seconds, but the scheduler floor is 300.
        let attempt_times = attempt_times.lock().unwrap();
        assert_eq!(attempt_times.len(), 3);
        assert_eq!(
            attempt_times[1] - attempt_times[0],
            Duration::from_secs(300)
        );
        assert_eq!(
            attempt_times[2] - attempt_times[1],
            Duration::from_secs(300)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn panicking_job_is_retried_then_marked_failed() {
        let conf = test_conf(JobRetryPolicy::Exponential, 10, 1, 1000);
        let job = ScriptedJob::new("panics", vec![ScriptedOutcome::Panic; 4]);
        let attempts = job.attempts.clone();
        let (tx, _rx) = watch::channel(());

        run_job(conf, Box::new(job), tx).await;

        // The initial attempt plus one retry, then the job stops.
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }
}
