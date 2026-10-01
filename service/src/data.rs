//! Build and publish the frontend data set (`/data/...`).
//!
//! The data set is generated from the loaded public export and handed to the
//! configured [`publish::DataPublisher`]: a local directory served by the
//! backend at the same `/data/...` addresses, or an Aliyun OSS bucket.

use axum::Router;
use axum::extract::Path;
use axum::extract::State;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use export::PublicExports;
use publish::DataBundle;
use publish::DataFile;
use serde_json::Value;
use serde_json::json;

use crate::AppState;
use crate::api::BizError;
use crate::api::BizResult;

/// Build the frontend data set: `index.txt` plus one
/// `Export{cat}_zh.json!00_{md5}` file per category.
///
/// When `versions` (the public export `Last-Modified` map) is given, each index
/// line is suffixed with the category's date (`file\tdate`), so the client can
/// read the upstream version from the same file.
pub(crate) fn build_bundle(
    pe: &PublicExports,
    versions: Option<&export::VersionMap>,
) -> DataBundle {
    let version_map = versions.map(versions_by_category).unwrap_or_default();

    let mut files = Vec::new();
    let mut index = String::new();

    for (cat, value) in pe {
        // the client expects `Relics` / `Arcane`, not `RelicArcane`
        if cat == "RelicArcane" {
            let (relics, arcane) = split_relic_arcane(value);
            push_file(
                &mut files,
                &mut index,
                "Relics",
                &relics,
                version_map.get("Relics"),
            );
            push_file(
                &mut files,
                &mut index,
                "Arcane",
                &arcane,
                version_map.get("Arcane"),
            );
            continue;
        }
        push_file(
            &mut files,
            &mut index,
            cat,
            value,
            version_map.get(cat.as_str()),
        );
    }

    DataBundle { index, files }
}

/// Re-key the per-file versions (`ExportWeapons_zh.json`) by category
/// (`Weapons`), so the client can look them up directly.
fn versions_by_category(versions: &export::VersionMap) -> serde_json::Map<String, Value> {
    let mut map = serde_json::Map::new();
    for (file, date) in versions {
        let cat = export::name_to_category(file);
        if cat == "RelicArcane" {
            map.insert("Relics".to_owned(), json!(date));
            map.insert("Arcane".to_owned(), json!(date));
        } else {
            map.insert(cat, json!(date));
        }
    }
    map
}

fn push_file(
    files: &mut Vec<DataFile>,
    index: &mut String,
    cat: &str,
    value: &Value,
    version: Option<&Value>,
) {
    let Ok(bytes) = serde_json::to_vec(value) else {
        return;
    };
    let md5 = format!("{:x}", md5::compute(&bytes));
    let name = format!("Export{cat}_zh.json!00_{md5}");
    index.push_str(&name);
    if let Some(version) = version.and_then(Value::as_str) {
        index.push('\t');
        index.push_str(version);
    }
    index.push('\n');
    files.push(DataFile::json(name, bytes));
}

/// Split the `RelicArcane` category into `Relics` and `Arcane`.
fn split_relic_arcane(value: &Value) -> (Value, Value) {
    let (relics, arcane): (Vec<Value>, Vec<Value>) = value
        .get("ExportRelicArcane")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter().cloned().partition(|item| {
                item.get("uniqueName")
                    .and_then(Value::as_str)
                    .is_some_and(|u| u.starts_with("/Lotus/Types/Game/Projections"))
            })
        })
        .unwrap_or_default();

    (
        json!({ "ExportRelics": relics }),
        json!({ "ExportArcane": arcane }),
    )
}

/// Build the data set from the currently loaded deps and publish it.
pub(crate) async fn publish_frontend_data(state: &AppState) -> BizResult<()> {
    // per-file `Last-Modified` versions written by the public export fetcher
    let versions = std::fs::read_to_string(state.deps.cache_dir().join("versions.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<export::VersionMap>(&s).ok());

    let bundle = {
        let deps = state.deps.read_deps().await;
        build_bundle(deps.public_exports(), versions.as_ref())
    };

    state
        .data_publisher
        .publish(&bundle)
        .await
        .map_err(|e| BizError::custom(format!("publish frontend data failed: {e}")))?;
    Ok(())
}

/// Routes serving the locally published data set at `/data/...`.
pub(crate) fn data_routes() -> Router<AppState> {
    Router::new().route("/{*path}", get(get_data_file))
}

async fn get_data_file(
    State(state): State<AppState>,
    Path(path): Path<String>,
) -> Result<Response, StatusCode> {
    let Some(dir) = state.data_dir.as_ref() else {
        return Err(StatusCode::NOT_FOUND);
    };

    // reject path traversal
    if path
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(StatusCode::BAD_REQUEST);
    }

    let bytes = tokio::fs::read(dir.join(&path))
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;

    let content_type = if path.ends_with(".txt") {
        "text/plain; charset=utf-8"
    } else {
        "application/json"
    };

    let mut resp = bytes.into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if path.ends_with("index.txt") {
        resp.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    Ok(resp)
}
