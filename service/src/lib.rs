mod api;

mod common;
mod data;
mod entities;
pub mod error;
mod job;
mod logging;
pub mod tls;
mod uap;

use crate::api::raw_world_state::DepState;
use crate::job::Job;
use crate::job::JobRegistry;
use crate::job::server_cert_job::ServerCertJob;
use crate::tls::TlsListener;
use crate::uap::UaExtractor;
use axum::Router;
use axum::extract::ConnectInfo;
use axum::http::StatusCode;
use axum::response::Redirect;
use axum::routing::any;
use axum::routing::post;
use axum::serve::Listener;
use error::Result;
use http::HeaderValue;
use http::Uri;
use http::uri::Authority;
use http::uri::Scheme;
use logging::init_logger;
use migration::Migrator;
use migration::MigratorTrait;
use publish::DataPublisher;
use sea_orm::ConnectOptions;
use sea_orm::Database;
use sea_orm::DatabaseConnection;
use settings::TlsSettings;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::signal;
use tokio::sync::RwLock;
use tokio::sync::broadcast::Receiver;
use tokio::sync::broadcast::Sender;
use tokio::sync::broadcast::{self};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use tower_http::cors::Any;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use tracing::error;
use tracing::info;

// #[derive(Clone)]
struct AppStateRaw {
    conn: DatabaseConnection,
    http_client: reqwest::Client,
    ua_extractor: UaExtractor,
    acme_token: Arc<RwLock<HashMap<String, String>>>,
    /// Effective settings, injected so request handlers can be tested without
    /// the process-wide `settings::get()` singleton.
    settings: settings::Settings,
    deps: DepState,
    /// publishes the generated site files (export data set + language tables)
    data_publisher: Arc<dyn DataPublisher>,
    /// local directory the export data set is served from (`/data/...`), if any
    data_dir: Option<PathBuf>,
    /// local directory the game language tables are served from
    /// (`/locale/...`), if any
    locale_dir: Option<PathBuf>,
    /// shared resolver used to hot-reload the TLS certificate after renewal
    tls_resolver: std::sync::OnceLock<Arc<tls::CertResolver>>,
}

impl AppStateRaw {
    pub async fn set_acme_token(&self, key: String, value: String) {
        self.acme_token.write().await.insert(key, value);
    }

    pub fn set_tls_resolver(&self, resolver: Arc<tls::CertResolver>) {
        let _ = self.tls_resolver.set(resolver);
    }

    /// Swap the in-memory TLS certificate/key pair with the files on disk.
    ///
    /// No-op when the TLS resolver has not been installed yet (e.g. while
    /// generating the very first certificate before the server starts).
    pub fn reload_tls_cert(
        &self,
        key: impl AsRef<std::path::Path>,
        cert: impl AsRef<std::path::Path>,
    ) -> std::io::Result<()> {
        if let Some(resolver) = self.tls_resolver.get() {
            resolver.reload(key, cert)?;
        }
        Ok(())
    }

    pub async fn get_acme_token(&self, key: &str) -> Option<String> {
        self.acme_token.read().await.get(key).cloned()
    }

    pub async fn clear_acme_token(&self) {
        self.acme_token.write().await.clear();
    }
}

async fn shutdown_signal(mut rx: Receiver<()>) {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
        _ = rx.recv() =>{}
    }
}

pub(crate) type AppState = Arc<AppStateRaw>;

/// Test-only app wiring: temporary directories, an in-memory-like SQLite
/// database and a local publisher, so API tests do not touch the workspace or
/// network.
#[cfg(test)]
pub(crate) mod test_support {
    use std::path::PathBuf;

    use super::*;
    use publish::LocalPublisher;

    #[allow(dead_code)]
    pub struct TestApp {
        pub state: AppState,
        /// keep the temporary directory alive for the duration of the test
        pub tempdir: tempfile::TempDir,
        pub data_dir: PathBuf,
        pub cache_dir: PathBuf,
    }

    /// A small language table shared by the API tests.
    pub fn fixture_language_table() -> HashMap<String, String> {
        HashMap::from([
            (
                "/Lotus/Language/Test/Hello".to_owned(),
                "你好 hello".to_owned(),
            ),
            (
                "/Lotus/Language/Test/Description".to_owned(),
                "描述文字".to_owned(),
            ),
        ])
    }

    pub async fn app() -> TestApp {
        let tempdir = tempfile::tempdir().expect("tempdir");
        let data_dir = tempdir.path().join("data");
        let cache_dir = tempdir.path().join("cache");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        std::fs::create_dir_all(&cache_dir).expect("cache dir");

        let table = fixture_language_table();
        let table_json = serde_json::to_vec(&table).expect("fixture language json");
        for lang in wf_cache::GameLang::ALL {
            std::fs::write(data_dir.join(lang.table_file_name()), &table_json)
                .expect("write fixture language table");
        }

        let db_path = tempdir.path().join("test.sqlite");
        let db_url = format!(
            "sqlite://{}?mode=rwc",
            db_path.to_string_lossy().replace('\\', "/")
        );
        let conn = Database::connect(&db_url).await.expect("test database");
        Migrator::up(&conn, None).await.expect("test migrations");

        let client = reqwest::Client::new();
        let deps = DepState::builder()
            .data_dir(data_dir.to_string_lossy().to_string())
            .cache_dir(cache_dir.to_string_lossy().to_string())
            .client(client.clone())
            .build();

        let publisher = Arc::new(LocalPublisher::new(tempdir.path().join("site")));
        let data_dir_published = publisher.data_dir();
        let locale_dir_published = publisher.locale_dir();
        let data_publisher: Arc<dyn DataPublisher> = publisher;

        let state = Arc::new(AppStateRaw {
            conn,
            http_client: client,
            ua_extractor: UaExtractor::new_from_embed(),
            acme_token: Arc::new(RwLock::new(HashMap::new())),
            settings: settings::Settings::default(),
            deps,
            data_publisher,
            data_dir: Some(data_dir_published),
            locale_dir: Some(locale_dir_published),
            tls_resolver: std::sync::OnceLock::new(),
        });

        TestApp {
            state,
            tempdir,
            data_dir,
            cache_dir,
        }
    }
}

#[cfg(test)]
mod test_support_compile_tests {
    use super::*;

    #[test]
    fn app_state_is_send_sync() {
        fn assert_send_sync<T: Send + Sync + 'static>() {}
        assert_send_sync::<AppState>();
    }
}

pub async fn serve() -> Result<()> {
    let settings = settings::load()?;
    let _guard = init_logger(&settings);
    #[cfg(debug_assertions)]
    {
        dbg!(&settings);
    }
    let mut opt = ConnectOptions::new(&settings.db.database_url);
    opt.sqlx_logging_level(log::LevelFilter::Debug);

    let conn = Database::connect(opt).await?;

    Migrator::up(&conn, None).await?;

    let http_client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        // .read_timeout(Duration::from_secs(5))
        // .connect_timeout(Duration::from_secs(1))
        .build()?;

    let ua_extractor = UaExtractor::new_from_embed();

    let deps = DepState::builder()
        .data_dir("data")
        .cache_dir("cache")
        .client(http_client.clone())
        .build();

    // The generated files are static files of the site: `data/...` holds the
    // export data set, `locale/...` the game language tables. Whatever serves the
    // site root serves them at those addresses.
    let (data_publisher, data_dir, locale_dir): (
        Arc<dyn DataPublisher>,
        Option<PathBuf>,
        Option<PathBuf>,
    ) = match &settings.data {
        settings::DataSettings::Local { site_root } => (
            Arc::new(publish::LocalPublisher::new(site_root)),
            Some(publish::data_dir_under(site_root)),
            Some(publish::locale_dir_under(site_root)),
        ),
        settings::DataSettings::Oss {
            site_root,
            endpoint,
            bucket,
            access_key_id,
            access_key_secret,
        } => {
            let publisher = publish::OssPublisher::new(
                endpoint,
                bucket,
                access_key_id,
                access_key_secret,
                site_root,
            )?;
            (Arc::new(publisher), None, None)
        }
    };

    let state = Arc::new(AppStateRaw {
        conn,
        http_client,
        ua_extractor,
        acme_token: Arc::new(RwLock::new(HashMap::new())),
        settings: settings.clone(),
        deps,
        data_publisher,
        data_dir,
        locale_dir,
        tls_resolver: std::sync::OnceLock::new(),
    });
    let (tx, rx) = broadcast::channel::<()>(10);
    let rx2 = tx.subscribe();

    // start control endpoint
    tokio::spawn(start_ctl_endpoint(tx.clone(), rx2));

    // start background jobs
    let job = JobRegistry::new(state.clone(), shutdown_signal(tx.subscribe()))?;
    tokio::task::spawn(job.start());

    // load public export on startup, then publish the frontend data set
    tokio::spawn({
        let state = state.clone();
        async move {
            match state.deps.load_deps().await {
                Ok(()) => {
                    if let Err(err) = data::publish_frontend_data(&state).await {
                        error!("failed to publish frontend data: {}", err);
                    }
                }
                Err(err) => error!("failed to load dependencies: {}", err),
            }
        }
    });

    // start other endpoints
    match &settings.server.tls {
        None => {
            let listener =
                TcpListener::bind((settings.server.addr.to_owned(), settings.server.port)).await?;
            info!("HTTP server listening on {}", listener.local_addr()?);
            // let rx3
            serve_app(listener, state.clone(), rx).await
        }

        Some(tls_opt) => {
            // setup http server
            let listener =
                TcpListener::bind((settings.server.addr.to_owned(), settings.server.port)).await?;
            info!("HTTP server listening on {}", listener.local_addr()?);
            let rx3 = tx.subscribe();

            let (http_ready_tx, mut http_ready_rx) = broadcast::channel::<()>(1);

            let http_handle = tokio::spawn(serve_app_or_redirect(
                tls_opt.clone(),
                listener,
                state.clone(),
                rx3,
                http_ready_tx,
            ));

            // setup https server
            if !tls_opt.cert.exists() || !tls_opt.key.exists() {
                http_ready_rx.recv().await.unwrap();

                let job = ServerCertJob::new(state.clone());
                job.job_body().await?;
            }
            let tls_resolver = tls::CertResolver::load(&tls_opt.key, &tls_opt.cert)?;
            state.set_tls_resolver(tls_resolver.clone());
            let rustls_config = tls::rustls_server_config_with_resolver(tls_resolver);
            let tls_acceptor = TlsAcceptor::from(rustls_config);
            let bind = (settings.server.addr.to_owned(), tls_opt.port);
            let tcp_listener = TcpListener::bind(bind).await?;
            info!("HTTPS server listening on {}.", tcp_listener.local_addr()?);
            let tls_listener = TlsListener::new(tls_acceptor, tcp_listener);
            let https_handle = tokio::spawn(serve_app(tls_listener, state.clone(), rx));

            // let rx3 = tx.subscribe();
            // await on both
            tokio::try_join!(flatten(http_handle), flatten(https_handle))?;

            info!("all server stopped");

            Ok(())
        }
    }
}

async fn flatten<T>(
    handle: JoinHandle<std::result::Result<T, crate::error::Error>>,
) -> std::result::Result<T, crate::error::Error> {
    match handle.await {
        Ok(Ok(result)) => Ok(result),
        Ok(Err(err)) => Err(err),
        Err(err) => Err(crate::error::Error::from(err)),
    }
}

async fn start_ctl_endpoint(tx: Sender<()>, rx: Receiver<()>) -> Result<()> {
    let listener = TcpListener::bind(("localhost", 54321)).await?;
    let app = control_router(tx);
    info!("control endpoint started at http://localhost:54321");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal(rx))
        .await;
    info!("control endpoint stopped");
    Ok(())
}

async fn serve_app_or_redirect<L>(
    opt: TlsSettings,
    listener: L,
    state: Arc<AppStateRaw>,
    rx: Receiver<()>,
    http_ready_tx: Sender<()>,
) -> Result<()>
where
    L: Listener<Addr = SocketAddr>,
    L::Addr: std::fmt::Display + std::fmt::Debug,
{
    let app = if opt.redirect_to_https {
        info!("redirect http to https is enabled");
        let host = state.settings.server.host.clone();
        redirect_to_https_router(state.clone(), host, opt.port)
    } else {
        app_router(state)
    };
    let app = app.into_make_service_with_connect_info::<SocketAddr>();
    http_ready_tx.send(()).unwrap();
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal(rx))
        .await;
    Ok(())
}

fn app_router(state: AppState) -> Router {
    let settings = state.settings.clone();
    let mut app = spa::spa(
        Router::new()
            .route(
                "/.well-known/acme-challenge/{token}",
                any(api::acme_handler),
            )
            .nest("/api", api::api_routes(state.clone()))
            .nest("/data", data::data_routes())
            .nest("/locale", data::locale_routes())
            .with_state(state),
        &settings.ui,
    );

    if let Some(cors) = settings.cors.clone() {
        let mut cors_layer = CorsLayer::new();
        if let Some(origins) = cors.allow_origin {
            cors_layer = match origins {
                settings::AllowOrigin::Any => cors_layer.allow_origin(Any),
                settings::AllowOrigin::Exact(origin) => {
                    cors_layer.allow_origin(origin.parse::<HeaderValue>().unwrap())
                }
                settings::AllowOrigin::List(origins) => {
                    let origins = origins
                        .iter()
                        .map(|s| s.parse::<HeaderValue>().unwrap())
                        .collect::<Vec<HeaderValue>>();
                    cors_layer.allow_origin(origins)
                }
            };
        };

        if let Some(a) = cors.allow_credentials {
            cors_layer = cors_layer.allow_credentials(a)
        };

        if let Some(headers) = cors.allow_headers {
            cors_layer = match headers {
                settings::AllowHeaders::Any => cors_layer.allow_headers(Any),
                settings::AllowHeaders::Exact(header_name) => {
                    cors_layer.allow_headers([header_name])
                }
                settings::AllowHeaders::List(header_names) => {
                    cors_layer.allow_headers(header_names)
                }
            }
        };

        if let Some(methods) = cors.allow_methods {
            cors_layer = match methods {
                settings::AllowMethods::Any => cors_layer.allow_methods(Any),
                settings::AllowMethods::Exact(method) => cors_layer.allow_methods(method),
                settings::AllowMethods::List(methods) => cors_layer.allow_methods(methods),
            }
        };
        if let Some(max_age) = cors.max_age {
            cors_layer = cors_layer.max_age(max_age)
        };

        app = app.layer(cors_layer);
    };

    app.layer(TraceLayer::new_for_http())
}

#[allow(unused)]
fn control_router(tx: Sender<()>) -> Router {
    Router::new().route(
        "/shutdown",
        post(|| async move {
            let _ = tx.send(()).unwrap();
            (StatusCode::OK, "shuting down")
        }),
    )
}

fn redirect_to_https_router(state: AppState, host: String, port: u16) -> Router {
    let a = Authority::from_maybe_shared(format!("{host}:{port}")).unwrap();
    Router::new()
        .route(
            "/.well-known/acme-challenge/{token}",
            any(api::acme_handler),
        )
        .fallback(
            async move |ConnectInfo(client_ip): ConnectInfo<SocketAddr>, uri: Uri| {
                let mut builder = Uri::builder().scheme(Scheme::HTTPS).authority(a);
                if let Some(pq) = uri.path_and_query() {
                    builder = builder.path_and_query(pq.to_owned());
                };

                let r_url = match builder.build() {
                    Ok(u) => u.to_string(),
                    Err(e) => {
                        error!("build redirect uri error : {e}");
                        format!("https://{host}:{port}/")
                    }
                };

                info!(?client_ip, "redirect from {uri} to {r_url}");
                Redirect::temporary(r_url.as_str())
            },
        )
        .with_state(state)
}

async fn serve_app<L>(listener: L, state: AppState, rx: Receiver<()>) -> Result<()>
where
    L: Listener<Addr = SocketAddr>,
{
    let app = app_router(state);

    let service = app.into_make_service_with_connect_info::<SocketAddr>();
    let addr = listener.local_addr()?;

    axum::serve(listener, service)
        .with_graceful_shutdown(shutdown_signal(rx))
        .await;
    info!("app stopped addr :{:?}", addr);
    Ok(())
}

#[cfg(test)]
mod tests {

    use std::net::SocketAddr;

    use axum::Router;
    use axum::extract::ConnectInfo;
    use axum::routing::any;
    // use axum_client_ip::ClientIp;
    use eyre::Result;
    use tokio::net::TcpListener;
    use tokio_rustls::TlsAcceptor;

    use crate::tls::TlsListener;
    use crate::tls::rustls_server_config;

    #[tokio::test]
    #[ignore = "this should be run manually"]
    async fn test_app() -> Result<()> {
        let tcp = TcpListener::bind(("localhost", 8080)).await?;
        let conf = rustls_server_config("self_signed_certs/key.pem", "self_signed_certs/cert.pem");
        let acceptor = TlsAcceptor::from(conf);
        let tls = TlsListener::new(acceptor, tcp);
        let app = Router::new().route("/", any(hello));

        let service = app.into_make_service_with_connect_info::<SocketAddr>();

        axum::serve(tls, service)
            // .with_graceful_shutdown(shutdown_signal(rx))
            .await;
    }

    async fn hello(ConnectInfo(info): ConnectInfo<SocketAddr>) -> String {
        format!("Hello, {}!", info)
    }
}
