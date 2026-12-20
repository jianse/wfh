//! Build and publish the frontend data set (`/data/...`).
//!
//! The data set is a set of static files. It is generated from the loaded public
//! export and handed to the configured [`publish::DataPublisher`], which writes
//! it below the configured site root (`<site root>/data`) on disk or uploads it
//! there inside an OSS bucket. The routes at the bottom of this module serve the
//! local case at the same `/data/...` addresses.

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

/// Build the export data set: `data/index.txt` plus one
/// `data/Export{cat}.json!00_{md5}` file per category.
///
/// The export is language independent: its text values are the game's internal
/// language keys, which a client resolves with whichever game language table it
/// selected. The language tables themselves live next to the data set, under
/// `locale/`, see [`publish::LOCALE_DIR`].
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
    // the index lists names relative to `data/`, the file carries its
    // site-relative path
    let name = format!("Export{cat}.json!00_{md5}");
    index.push_str(&name);
    if let Some(version) = version.and_then(Value::as_str) {
        index.push('\t');
        index.push_str(version);
    }
    index.push('\n');
    files.push(DataFile::json(
        format!("{}/{name}", publish::DATA_DIR),
        bytes,
    ));
}

/// Split the `RelicArcane` category into `Relics` and `Arcane`.
///
/// The neutral transform already emits `ExportRelics` / `ExportArcane`; a
/// legacy `ExportRelicArcane` payload is still split for compatibility.
fn split_relic_arcane(value: &Value) -> (Value, Value) {
    if let (Some(relics), Some(arcane)) = (
        value.get("ExportRelics").cloned(),
        value.get("ExportArcane").cloned(),
    ) {
        return (
            json!({ "ExportRelics": relics }),
            json!({ "ExportArcane": arcane }),
        );
    }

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

/// Site-relative path a game language table is published at.
fn lang_file_path(lang: wf_cache::GameLang) -> String {
    format!("{}/{}", publish::LOCALE_DIR, lang.table_file_name())
}

/// Build the data set from the currently loaded deps and publish it.
pub(crate) async fn publish_frontend_data(state: &AppState) -> BizResult<()> {
    // per-file `Last-Modified` versions written by the public export fetcher
    let versions = std::fs::read_to_string(state.deps.cache_dir().join("versions.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<export::VersionMap>(&s).ok());

    let bundle = {
        let deps = state.deps.read_deps().await;

        // Everything below is empty before the first load finishes, so
        // publishing now would replace the live data set with an empty one.
        if !deps.is_initialized() {
            tracing::warn!("skipping the frontend data publish: deps are not loaded yet");
            return Ok(());
        }

        // The export is already language neutral — it was keyed while the deps
        // were loaded — so there is nothing to rewrite here any more.
        let mut bundle = build_bundle(deps.public_exports(), versions.as_ref());
        drop(deps);

        // Publish one table per game language; the client picks the one it needs
        // and resolves the language keys of the export with it. The tables are read
        // from disk here and released again — the deps never hold one.
        for lang in wf_cache::GameLang::ALL {
            let table = match state.deps.language_table(lang) {
                Ok(table) => table,
                Err(err) => {
                    tracing::warn!("failed to read the {} language table: {err}", lang.id());
                    continue;
                }
            };
            if table.is_empty() {
                tracing::warn!("no {} language table to publish", lang.id());
                continue;
            }
            match serde_json::to_vec(&table) {
                Ok(bytes) => bundle
                    .files
                    .push(DataFile::json(lang_file_path(lang), bytes)),
                Err(err) => {
                    tracing::warn!("failed to serialize {} language table: {err}", lang.id())
                }
            }
        }

        bundle
    };

    state
        .data_publisher
        .publish(&bundle)
        .await
        .map_err(|e| BizError::custom(format!("publish frontend data failed: {e}")))?;
    Ok(())
}

/// Routes serving the locally published export data set at `/data/...`.
///
/// The directory served is `<site root>/data` ([`publish::data_dir_under`]); a
/// site root served by anything else (a web server, the Vite dev server, or the
/// `embed` handler) exposes the very same addresses.
pub(crate) fn data_routes() -> Router<AppState> {
    Router::new().route("/{*path}", get(get_data_file))
}

/// Routes serving the game language tables at `/locale/...`.
///
/// The directory served is `<site root>/locale` ([`publish::locale_dir_under`]).
pub(crate) fn locale_routes() -> Router<AppState> {
    Router::new().route("/{*path}", get(get_locale_file))
}

async fn get_data_file(
    State(state): State<AppState>,
    Path(path): Path<String>,
) -> Result<Response, StatusCode> {
    serve_site_file(state.data_dir.as_deref(), &path).await
}

async fn get_locale_file(
    State(state): State<AppState>,
    Path(path): Path<String>,
) -> Result<Response, StatusCode> {
    serve_site_file(state.locale_dir.as_deref(), &path).await
}

/// Read one file of a published site directory.
async fn serve_site_file(
    dir: Option<&std::path::Path>,
    path: &str,
) -> Result<Response, StatusCode> {
    let Some(dir) = dir else {
        return Err(StatusCode::NOT_FOUND);
    };

    // reject path traversal
    if path
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(StatusCode::BAD_REQUEST);
    }

    let bytes = tokio::fs::read(dir.join(path))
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wf_cache::GameLang;

    /// The neutral transform already splits `RelicArcane` into
    /// `ExportRelics` / `ExportArcane`; the publisher must keep both arrays.
    #[test]
    fn new_relic_arcane_shape_publishes_relics_and_arcane() {
        let mut pe: PublicExports = Default::default();
        pe.insert(
            "RelicArcane".to_owned(),
            json!({
                "ExportRelics": [{ "uniqueName": "/Lotus/Types/Game/Projections/T1VoidProjectionA" }],
                "ExportArcane": [{ "uniqueName": "/Lotus/Upgrades/CosmeticEnhancers/Offensive/X" }]
            }),
        );

        let bundle = build_bundle(&pe, None);
        let get = |category: &str| {
            let name = format!("data/Export{category}.json!00_");
            let file = bundle
                .files
                .iter()
                .find(|file| file.name.starts_with(&name))
                .unwrap();
            serde_json::from_slice::<Value>(&file.bytes).unwrap()
        };

        assert_eq!(get("Relics")["ExportRelics"].as_array().unwrap().len(), 1);
        assert_eq!(get("Arcane")["ExportArcane"].as_array().unwrap().len(), 1);
        assert!(bundle.index.contains("ExportRelics.json!00_"));
        assert!(bundle.index.contains("ExportArcane.json!00_"));
    }

    /// Export files must not carry a language in their name any more, and must
    /// be published under `data/`.
    #[test]
    fn export_file_names_are_language_neutral() {
        let mut pe: PublicExports = Default::default();
        pe.insert("ExportWeapons".to_owned(), json!({ "ExportWeapons": [] }));
        pe.insert("ExportRecipes".to_owned(), json!({ "ExportRecipes": [] }));

        let bundle = build_bundle(&pe, None);

        // the index lists names relative to `data/`
        assert!(
            bundle.index.contains("ExportWeapons.json!00_"),
            "{}",
            bundle.index
        );
        assert!(
            bundle.index.contains("ExportRecipes.json!00_"),
            "{}",
            bundle.index
        );
        assert!(!bundle.index.contains("_zh"), "{}", bundle.index);
        assert!(!bundle.index.contains("data/"), "{}", bundle.index);

        for file in &bundle.files {
            assert!(file.name.starts_with("data/"), "{}", file.name);
            assert!(!file.name.contains("_zh"), "{}", file.name);
        }
    }

    /// The game language tables are published next to the data set, under
    /// `locale/`.
    #[test]
    fn language_tables_are_published_under_locale() {
        assert_eq!(publish::DATA_DIR, "data");
        assert_eq!(publish::LOCALE_DIR, "locale");

        assert_eq!(lang_file_path(GameLang::CnZh), "locale/lang.cn_zh.json");
        assert_eq!(lang_file_path(GameLang::IntlZh), "locale/lang.intl_zh.json");
        assert_eq!(lang_file_path(GameLang::IntlEn), "locale/lang.intl_en.json");

        // and they are not part of the export data directory
        for lang in GameLang::ALL {
            assert!(!lang_file_path(lang).starts_with("data/"));
        }
    }

    /// One table per game language, named `lang.<id>.json`.
    #[test]
    fn language_tables_are_named_per_language() {
        let names: Vec<String> = GameLang::ALL
            .into_iter()
            .map(GameLang::table_file_name)
            .collect();

        assert_eq!(
            names,
            ["lang.cn_zh.json", "lang.intl_zh.json", "lang.intl_en.json"]
        );
        assert_eq!(GameLang::from_id("cn_zh"), Some(GameLang::CnZh));
    }
}
