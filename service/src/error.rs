use config::ConfigError;
use sea_orm::DbErr;
use thiserror::Error;

use crate::api::BizError;

#[derive(Error, Debug)]
pub enum Error {
    #[error(transparent)]
    Config(#[from] ConfigError),

    #[error(transparent)]
    Db(#[from] DbErr),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Biz(#[from] BizError),

    #[error(transparent)]
    HttpClient(#[from] reqwest::Error),

    #[error(transparent)]
    Join(#[from] tokio::task::JoinError),

    #[error(transparent)]
    Publish(#[from] publish::PublishError),

    #[error("invalid job configuration: {0}")]
    JobConfig(String),
}

pub type Result<T> = std::result::Result<T, Error>;
