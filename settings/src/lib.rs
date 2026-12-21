mod defaults;
mod helpers;

use std::collections::HashMap;
use std::fmt::Display;
use std::path::Path;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use argon2::Argon2;
use argon2::PasswordHash;
use argon2::PasswordHasher;
use argon2::PasswordVerifier;
// use argon2::password_hash::SaltString;
// use argon2::password_hash::rand_core::OsRng;
use config::Config;
use config::ConfigError;
use helpers::DurationString;
use indexmap::IndexMap;
use rand::RngExt;
use rand::distr::Alphanumeric;
use rand::rng;
use serde::Deserialize;
use serde::Serialize;
use serde_with::TryFromInto;
use serde_with::serde_as;
use thiserror::Error;
use tracing::error;
use tracing::info;

#[derive(Deserialize, Serialize, Debug, Default, Clone)]
#[serde(default)]
pub struct Settings {
    /// server settings
    pub server: ServerSettings,

    /// database settings
    pub db: DatabaseSettings,

    /// auth settings
    pub auth: AuthenticateSettings,

    /// ui settings
    pub ui: UiSettings,

    /// log settings
    pub log: LogSettings,

    /// cors settings
    pub cors: Option<CorsSettings>,

    /// job settings
    pub job: JobSettings,

    /// frontend data publishing settings
    pub data: DataSettings,
}

/// Where the generated frontend data set is written.
///
/// The data set is a set of static files and always lives below
/// `<site root>/data`, so every deployment serves it at the same `/data/...`
/// addresses.
#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(tag = "publisher")]
pub enum DataSettings {
    /// Write to `<site_root>/data` on disk.
    ///
    /// The backend serves that directory at `/data/...`; the Vite dev server
    /// does the same when `site_root` is its public directory.
    #[serde(alias = "local")]
    Local {
        /// Directory holding the site's static files (default `ui/public`).
        #[serde(default = "default_site_root")]
        site_root: PathBuf,
    },
    /// Upload to an Aliyun OSS bucket, below `<site_root>/data/...`.
    #[serde(alias = "oss")]
    Oss {
        /// Bucket prefix the site is served from (default: the bucket root).
        #[serde(default = "default_oss_site_root")]
        site_root: String,
        endpoint: String,
        bucket: String,
        access_key_id: String,
        access_key_secret: String,
    },
}

/// Site root of the Vite development tree: its `public/` directory is what the
/// dev server serves at `/`.
fn default_site_root() -> PathBuf {
    "ui/public".into()
}

/// Site root of the built UI, which is also what the `embed` build embeds.
fn default_built_site_root() -> PathBuf {
    "ui/dist".into()
}

fn default_oss_site_root() -> String {
    String::new()
}

impl Default for DataSettings {
    fn default() -> Self {
        DataSettings::Local {
            site_root: default_site_root(),
        }
    }
}

impl DataSettings {
    /// The default publisher for a given UI source.
    ///
    /// * `Local`: the dev server serves the Vite public directory, so the data
    ///   set goes to `ui/public/data` and is served without the backend.
    /// * `Embed` / `None`: the UI is built from `ui/dist`, so the data set goes
    ///   to `ui/dist/data`; the backend still serves it at `/data/...`.
    pub fn for_ui(ui: &UiSettings) -> Self {
        match ui {
            UiSettings::Local { .. } => DataSettings::Local {
                site_root: default_site_root(),
            },
            UiSettings::Embed | UiSettings::None => DataSettings::Local {
                site_root: default_built_site_root(),
            },
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Default, Clone, Copy)]
pub enum JobRetryPolicy {
    #[serde(alias = "fixed")]
    Fixed,

    #[serde(alias = "linear")]
    Linear,

    #[default]
    #[serde(alias = "exponential")]
    Exponential,
}

#[derive(Deserialize, Serialize, Debug, Default, Clone)]
pub struct JobSettingOverrides {
    pub interval_secs: Option<u64>,
    pub retry_policy: Option<JobRetryPolicy>,
    pub max_retries: Option<u32>,
    pub timeout_secs: Option<u64>,
    /// Upper bound for linear/exponential retry delays.
    pub max_backoff_secs: Option<u64>,
    #[serde(default = "defaults::bool::_true")]
    pub enabled: bool,
}

/// Configuration for an external background job executable.
///
/// The task name is the key of [`JobSettings::plugins`]; `args` and `config`
/// are passed to the worker by the service's plugin adapter.
#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct PluginJobSpec {
    /// Executable to launch. Relative paths resolve against the Host working
    /// directory; absolute paths are recommended for deployment.
    pub command: PathBuf,
    #[serde(default)]
    pub args: Vec<String>,
    /// Non-sensitive configuration passed verbatim to the worker.
    #[serde(default)]
    pub config: serde_json::Value,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct JobSettings {
    pub interval_secs: u64,
    pub retry_policy: JobRetryPolicy,
    pub max_retries: u32,
    pub timeout_secs: u64,
    /// Upper bound for linear/exponential retry delays. The effective bound
    /// is never smaller than `interval_secs`.
    #[serde(default = "default_job_max_backoff_secs")]
    pub max_backoff_secs: u64,
    #[serde(default)]
    pub plugins: HashMap<String, PluginJobSpec>,
    #[serde(default = "Default::default")]
    pub overrides: HashMap<String, JobSettingOverrides>,
}

fn default_job_max_backoff_secs() -> u64 {
    24 * 60 * 60
}

impl Default for JobSettings {
    fn default() -> Self {
        Self {
            interval_secs: 10 * 60,
            retry_policy: Default::default(),
            max_retries: 5,
            timeout_secs: 30,
            max_backoff_secs: default_job_max_backoff_secs(),
            plugins: Default::default(),
            overrides: Default::default(),
        }
    }
}

#[serde_as]
#[derive(Deserialize, Serialize, Debug, Default, Clone)]
pub struct CorsSettings {
    pub allow_origin: Option<AllowOrigin>,

    pub allow_methods: Option<AllowMethods>,

    pub allow_headers: Option<AllowHeaders>,

    pub allow_credentials: Option<bool>,

    #[serde_as(as = "Option<TryFromInto<DurationString>>")]
    pub max_age: Option<Duration>,
}

#[serde_as]
#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(untagged)]
pub enum AllowHeaders {
    #[serde(rename = "*")]
    Any,
    Exact(#[serde_as(as = "serde_with::DisplayFromStr")] http::HeaderName),
    List(#[serde_as(as = "Vec<serde_with::DisplayFromStr>")] Vec<http::HeaderName>),
}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(untagged)]
pub enum AllowOrigin {
    #[serde(rename = "*")]
    Any,
    Exact(String),
    List(Vec<String>),
}

#[serde_as]
#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(untagged)]
pub enum AllowMethods {
    #[serde(rename = "*")]
    Any,
    Exact(#[serde_as(as = "serde_with::DisplayFromStr")] http::Method),
    List(#[serde_as(as = "Vec<serde_with::DisplayFromStr>")] Vec<http::Method>),
}

#[derive(Deserialize, Serialize, Debug, Clone)]
// #[serde(default)]
pub struct LogSettings {
    #[serde(default = "default_log_level")]
    pub level: IndexMap<String, LogLevel>,

    pub file: Option<LogFileSettings>,
}

impl Default for LogSettings {
    fn default() -> Self {
        Self {
            level: default_log_level(),
            file: Default::default(),
        }
    }
}

fn default_log_level() -> IndexMap<String, LogLevel> {
    let mut map = IndexMap::new();
    map.insert("root".to_string(), LogLevel::Info);
    map
}

#[derive(Deserialize, Serialize, Debug, Default, Clone)]
pub struct LogFileSettings {
    #[serde(default = "default_log_file_root")]
    pub root: PathBuf,

    pub prefix: String,

    #[serde(default = "defaults::bool::_true")]
    pub non_blocking: bool,

    #[serde(default = "Default::default")]
    pub rotate: LogRotate,
}

#[derive(Deserialize, Serialize, Debug, Default, Clone)]
pub enum LogRotate {
    #[serde(alias = "never")]
    Never,

    #[default]
    #[serde(alias = "daily")]
    Daily,

    #[serde(alias = "hourly")]
    Hourly,
}

fn default_log_file_root() -> PathBuf {
    ".".into()
}

#[derive(Deserialize, Serialize, Debug, Default, Clone)]
pub enum LogLevel {
    #[serde(alias = "trace")]
    Trace,
    #[serde(alias = "debug")]
    Debug,
    #[default]
    #[serde(alias = "info")]
    Info,
    #[serde(alias = "warn")]
    Warn,
    #[serde(alias = "error")]
    Error,
}
impl Display for LogLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LogLevel::Trace => f.write_str("trace"),
            LogLevel::Debug => f.write_str("debug"),
            LogLevel::Info => f.write_str("info"),
            LogLevel::Warn => f.write_str("warn"),
            LogLevel::Error => f.write_str("error"),
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Default, Clone)]
#[serde(tag = "source")]
pub enum UiSettings {
    /// embed in binary
    #[default]
    #[serde(alias = "embed")]
    Embed,
    /// local dir
    #[serde(alias = "local")]
    Local { path: PathBuf },
    /// no ui just api
    // #[default]
    #[serde(alias = "none")]
    None,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct ServerSettings {
    /// server host default is `localhost`
    pub host: String,

    /// server address default is `127.0.0.1`
    pub addr: String,

    /// server port default is `80`
    pub port: u16,

    /// settings about tls default is `None`
    /// witch mean do not use tls
    pub tls: Option<TlsSettings>,
}
#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct TlsSettings {
    #[serde(default = "default_tls_port")]
    pub port: u16,
    pub cert: PathBuf,
    pub key: PathBuf,
    pub acme: Option<AcmeSettings>,
    #[serde(default = "defaults::bool::_false")]
    pub redirect_to_https: bool,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct AcmeSettings {
    /// acme email
    pub email: String,
    /// acme server Let's Encrypt or something else
    pub server: String,
    /// agree to acme terms of service
    pub agree_tos: bool,
    /// acme config directory
    pub config_dir: PathBuf,
    /// Rotate an existing legacy (P-256) ACME account key to P-384 using the
    /// ACME key-change flow. Disabled by default because it changes the account
    /// credential stored by the CA; enable it explicitly after upgrading.
    #[serde(default)]
    pub auto_rotate_key: bool,
}

fn default_tls_port() -> u16 {
    443
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            host: "localhost".to_owned(),
            addr: "127.0.0.1".to_owned(),
            port: 80,
            tls: None,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct DatabaseSettings {
    pub database_url: String,
}

impl Default for DatabaseSettings {
    fn default() -> Self {
        Self {
            database_url: "sqlite://wf_api.sqlite?mode=rwc".to_owned(),
        }
    }
}

/// configuration for jwt
#[derive(Deserialize, Serialize, Debug, Clone, Default)]
pub struct AuthenticateSettings {
    pub token: TokenSettings,
    pub pwd_hasher: PwdHasher,
}

#[serde_as]
#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct TokenSettings {
    pub secret_key: String,
    #[serde_as(as = "TryFromInto<DurationString>")]
    pub refresh_valid: Duration,

    #[serde_as(as = "TryFromInto<DurationString>")]
    pub token_valid: Duration,
    pub issuer: String,
}

impl Default for TokenSettings {
    fn default() -> Self {
        // 48 alphanumeric characters ≈ 286 bits of entropy; an HMAC-SHA256
        // secret should not be shorter than the hash output.
        let rand_string: String = rng()
            .sample_iter(&Alphanumeric)
            .take(48)
            .map(char::from)
            .collect();

        Self {
            issuer: "wf_api".to_owned(),
            secret_key: rand_string,
            // 30 days
            refresh_valid: Duration::from_hours(24 * 30),

            // 5 minutes
            token_valid: Duration::from_mins(5),
        }
    }
}

fn init_settings() -> Result<Settings, ConfigError> {
    let path = CONFIG_PATH.get_or_init(|| PathBuf::from("config.toml"));
    let defaults = Settings::default();

    let default_settings = Config::try_from(&defaults)?;
    let l_settings = Config::builder()
        .add_source(default_settings)
        .add_source(config::File::from(path.as_path()).required(false))
        .build()?;
    let mut result = l_settings.try_deserialize::<Settings>()?;

    // when the config file doesn't set `[data]`, pick a publisher that matches
    // the configured `[ui]` source
    let has_data = Config::builder()
        .add_source(config::File::from(path.as_path()).required(false))
        .build()?
        .get_table("data")
        .is_ok();
    if !has_data {
        result.data = DataSettings::for_ui(&result.ui);
    }

    if result.auth.token.secret_key == defaults.auth.token.secret_key {
        info!(
            "generated JWT secret  key: \"{}\" . If you want use fixed JWT secret key please setup \"auth.token.secret_key\"",
            defaults.auth.token.secret_key
        );
    }
    if result.auth.token.secret_key.len() < 32 {
        tracing::warn!(
            "auth.token.secret_key is shorter than 32 bytes; configure a random secret of at least 32 bytes (changing it invalidates existing access tokens)"
        );
    }

    result.auth.pwd_hasher.try_init().unwrap();

    result
        .log
        .level
        .entry("root".to_owned())
        .or_insert(LogLevel::Info);

    Ok(result)
}

pub fn set_default_config_path<P: AsRef<Path>>(path: P) {
    CONFIG_PATH.set(PathBuf::from(path.as_ref())).unwrap();
}

/// Load the settings from the configured path (or defaults).
///
/// Prefer this over the deprecated [`get`] singleton: the caller owns the
/// resulting `Settings` and can inject it into services and tests.
pub fn load() -> Result<Settings, ConfigError> {
    init_settings()
}

static CONFIG_PATH: OnceLock<PathBuf> = OnceLock::new();
static SETTINGS: OnceLock<Settings> = OnceLock::new();

#[deprecated(
    since = "0.1.0",
    note = "use `settings::load()` or inject `Settings` instead of the global singleton"
)]
pub fn get() -> &'static Settings {
    SETTINGS.get_or_init(|| init_settings().unwrap())
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(tag = "name", content = "options")]
pub enum PwdHasher {
    #[serde(alias = "bcrypt")]
    Bcrypt(Option<BcryptOptions>),

    #[serde(alias = "argon2")]
    Argon2(Option<Argon2Options>),
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy)]
pub struct BcryptOptions {
    pub cost: u32,
}
impl Default for BcryptOptions {
    fn default() -> Self {
        Self { cost: 10 }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Default, Copy)]
pub struct Argon2Options {
    algorithm: Argon2Algorithm,
    version: Argon2Version,
    params: Argon2Params,
}

impl Default for PwdHasher {
    fn default() -> Self {
        PwdHasher::Argon2(None)
    }
}

#[derive(Deserialize, Serialize, Default, Debug, Clone, Copy)]
pub enum Argon2Algorithm {
    Argon2d,
    Argon2i,
    #[default]
    Argon2id,
}

impl From<Argon2Algorithm> for argon2::Algorithm {
    fn from(value: Argon2Algorithm) -> Self {
        match value {
            Argon2Algorithm::Argon2d => argon2::Algorithm::Argon2d,
            Argon2Algorithm::Argon2i => argon2::Algorithm::Argon2i,
            Argon2Algorithm::Argon2id => argon2::Algorithm::Argon2id,
        }
    }
}

#[derive(Deserialize, Serialize, Default, Debug, Clone, Copy)]
pub enum Argon2Version {
    V0x10,
    #[default]
    V0x13,
}

impl From<Argon2Version> for argon2::Version {
    fn from(value: Argon2Version) -> Self {
        match value {
            Argon2Version::V0x10 => argon2::Version::V0x10,
            Argon2Version::V0x13 => argon2::Version::V0x13,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy)]
pub struct Argon2Params {
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
    output_len: Option<usize>,
}

impl TryInto<argon2::Params> for Argon2Params {
    type Error = PwdHasherError;

    fn try_into(self) -> Result<argon2::Params, Self::Error> {
        argon2::Params::new(self.m_cost, self.t_cost, self.p_cost, self.output_len)
            .map_err(PwdHasherError::ParseArgon2Params)
    }
}

impl Default for Argon2Params {
    fn default() -> Self {
        Self {
            m_cost: argon2::Params::DEFAULT_M_COST,
            t_cost: argon2::Params::DEFAULT_T_COST,
            p_cost: argon2::Params::DEFAULT_P_COST,
            output_len: None,
        }
    }
}

// pub struct PwdHasher {}
#[derive(Debug, Error)]
pub enum PwdHasherError {
    #[error("parse argon2 params error. {0}")]
    ParseArgon2Params(argon2::Error),

    #[error(transparent)]
    BcryptHash(bcrypt::BcryptError),

    #[error("password hash error, {0}")]
    Argon2Hash(argon2::password_hash::Error),

    #[error(transparent)]
    BcryptVerify(bcrypt::BcryptError),

    #[error(transparent)]
    Argon2Verify(argon2::password_hash::phc::Error),

    #[error("unknown hash format")]
    UnknownHashFormat,
}

impl PwdHasher {
    pub fn try_init(&self) -> Result<(), PwdHasherError> {
        match self {
            PwdHasher::Bcrypt(..) => Ok(()),
            PwdHasher::Argon2(opt) => {
                if let Some(opt) = opt {
                    let _: argon2::Params = opt.params.try_into()?;
                }
                Ok(())
            }
        }
    }

    pub fn hash<P: AsRef<[u8]>>(&self, password: P) -> Result<String, PwdHasherError> {
        match self {
            PwdHasher::Bcrypt(opt) => {
                let opt = opt.unwrap_or(BcryptOptions::default());
                Ok(bcrypt::hash(password, opt.cost).map_err(PwdHasherError::BcryptHash)?)
            }
            PwdHasher::Argon2(opt) => {
                let hasher = if let Some(opt) = opt {
                    Argon2::new(
                        opt.algorithm.into(),
                        opt.version.into(),
                        opt.params.try_into()?,
                    )
                } else {
                    Argon2::default()
                };
                Ok(hasher
                    .hash_password(password.as_ref())
                    .map_err(PwdHasherError::Argon2Hash)?
                    .to_string())
            }
        }
    }

    pub fn verify<P: AsRef<[u8]>>(&self, password: P, hash: &str) -> Result<bool, PwdHasherError> {
        // hash.starts_with("pat")
        match hash {
            hash if hash.starts_with("$2b") => {
                Ok(bcrypt::verify(password, hash).map_err(PwdHasherError::BcryptVerify)?)
            }
            hash if hash.starts_with("$argon2") => {
                let parsed_hash = PasswordHash::new(hash).map_err(PwdHasherError::Argon2Verify)?;
                Ok(Argon2::default()
                    .verify_password(password.as_ref(), &parsed_hash)
                    .is_ok())
            }
            hash => {
                error!("unknown pwd hash format! \"{hash}\"");
                Err(PwdHasherError::UnknownHashFormat)
            }
        }
    }
}

#[cfg(test)]
mod data_settings_tests {
    use super::*;

    #[test]
    fn default_data_settings_round_trips() {
        let defaults = Settings::default();
        let source = Config::try_from(&defaults).unwrap();
        let config = Config::builder().add_source(source).build().unwrap();
        let parsed = config.try_deserialize::<Settings>().unwrap();
        assert!(matches!(parsed.data, DataSettings::Local { .. }));
    }

    #[test]
    fn parses_local_and_oss() {
        let local: Settings = Config::builder()
            .add_source(config::File::from_str(
                "[data]\npublisher = \"local\"\nsite_root = \"custom\"",
                config::FileFormat::Toml,
            ))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        match local.data {
            DataSettings::Local { site_root } => assert_eq!(site_root, PathBuf::from("custom")),
            _ => panic!("expected local"),
        }

        // a `[data]` section without `site_root` still gets a usable default
        let no_root: Settings = Config::builder()
            .add_source(config::File::from_str(
                "[data]\npublisher = \"local\"",
                config::FileFormat::Toml,
            ))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        match no_root.data {
            DataSettings::Local { site_root } => {
                assert_eq!(site_root, PathBuf::from("ui/public"))
            }
            _ => panic!("expected local"),
        }

        let oss: Settings = Config::builder()
            .add_source(config::File::from_str(
                "[data]\npublisher = \"oss\"\nsite_root = \"wfh-site\"\nendpoint = \"e\"\nbucket = \"b\"\naccess_key_id = \"k\"\naccess_key_secret = \"s\"",
                config::FileFormat::Toml,
            ))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        match oss.data {
            DataSettings::Oss { site_root, .. } => assert_eq!(site_root, "wfh-site"),
            _ => panic!("expected oss"),
        }

        // an OSS site at the bucket root uses an empty prefix
        let oss_root: Settings = Config::builder()
            .add_source(config::File::from_str(
                "[data]\npublisher = \"oss\"\nendpoint = \"e\"\nbucket = \"b\"\naccess_key_id = \"k\"\naccess_key_secret = \"s\"",
                config::FileFormat::Toml,
            ))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        match oss_root.data {
            DataSettings::Oss { site_root, .. } => assert!(site_root.is_empty()),
            _ => panic!("expected oss"),
        }
    }

    #[test]
    fn data_follows_ui() {
        // the dev server serves the Vite public directory
        match DataSettings::for_ui(&UiSettings::Local {
            path: "ui/dist".into(),
        }) {
            DataSettings::Local { site_root } => assert_eq!(site_root, PathBuf::from("ui/public")),
            _ => panic!("expected local"),
        }
        // the built UI, and therefore the embedded one, lives in ui/dist
        for ui in [UiSettings::Embed, UiSettings::None] {
            match DataSettings::for_ui(&ui) {
                DataSettings::Local { site_root } => {
                    assert_eq!(site_root, PathBuf::from("ui/dist"))
                }
                _ => panic!("expected local"),
            }
        }
    }

    #[test]
    fn parses_plugin_jobs_with_defaults_and_overrides() {
        let defaults = Config::try_from(&Settings::default()).unwrap();
        let settings: Settings = Config::builder()
            .add_source(defaults)
            .add_source(config::File::from_str(
                r#"
[job.overrides.oss_https]
interval_secs = 300
max_backoff_secs = 21600
enabled = true

[job.plugins.oss_https]
command = "./plugins/oss-https-updater"
args = ["run"]

[job.plugins.oss_https.config]
domain = "wfh.ntboy.top"
retries = 3
"#,
                config::FileFormat::Toml,
            ))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();

        assert!(Settings::default().job.plugins.is_empty());
        assert_eq!(settings.job.max_backoff_secs, 86400);
        let plugin = &settings.job.plugins["oss_https"];
        assert_eq!(plugin.command, PathBuf::from("./plugins/oss-https-updater"));
        assert_eq!(plugin.args, ["run"]);
        assert_eq!(plugin.config["domain"], "wfh.ntboy.top");
        assert_eq!(plugin.config["retries"], 3);
        let overrides = &settings.job.overrides["oss_https"];
        assert_eq!(overrides.interval_secs, Some(300));
        assert_eq!(overrides.max_backoff_secs, Some(21600));

        let minimal: Settings = Config::builder()
            .add_source(Config::try_from(&Settings::default()).unwrap())
            .add_source(config::File::from_str(
                "[job.plugins.minimal]\ncommand = \"worker\"",
                config::FileFormat::Toml,
            ))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        let minimal_plugin = &minimal.job.plugins["minimal"];
        assert!(minimal_plugin.args.is_empty());
        assert!(minimal_plugin.config.is_null());
    }
}
