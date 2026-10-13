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
use std::collections::HashMap;

use crate::AppState;
use crate::api::BizError;
use crate::api::BizResult;

/// File name of the `unique_name -> prop -> language key` wire map in the deps
/// data directory.
///
/// It is *not* published: it is only needed server side, to turn the processed
/// export into its language independent form.
const WIRE_FILE: &str = "wire.json";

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

/// Reverse index of CN texts that belong to exactly one language key.
///
/// The per-item pass can only replace values whose `(uniqueName, prop)` the wire
/// map describes, which leaves the text of nested structures alone (relic reward
/// names, recipe ingredients, mod stat lines). Those are still *some* table's
/// text, so they can be keyed by exact text instead — but only when the text is
/// unambiguous and looks like real translated text, so that a short or ASCII
/// value can not collide with an ordinary data field.
fn unique_text_index(
    wire_file: &std::path::Path,
    cn_table: &indexmap::IndexMap<String, String>,
) -> HashMap<String, String> {
    let Ok(wire) = export::load_wire_map(wire_file) else {
        tracing::warn!("failed to load the wire map for the text index");
        return HashMap::new();
    };

    // text -> the single key it belongs to, or None once a second key claims it
    let mut candidates: HashMap<&str, Option<&str>> = HashMap::new();
    for props in wire.values() {
        for (prop, key) in props {
            if !matches!(prop.as_str(), "name" | "description" | "abilityName") {
                continue;
            }
            let Some(text) = cn_table.get(key) else {
                continue;
            };
            if text.len() < 2 || text.is_ascii() || text.starts_with("/Lotus/Language") {
                continue;
            }
            match candidates.get(text.as_str()) {
                None => {
                    candidates.insert(text, Some(key));
                }
                Some(Some(other)) if *other != key => {
                    candidates.insert(text, None);
                }
                _ => {}
            }
        }
    }

    candidates
        .into_iter()
        .filter_map(|(text, key)| key.map(|key| (text.to_owned(), key.to_owned())))
        .collect()
}

/// Replace every string value equal to one of `index`'s texts.
fn replace_unique_texts(value: &mut Value, index: &HashMap<String, String>) -> usize {
    let mut replaced = 0;
    match value {
        Value::Array(items) => {
            for item in items {
                replaced += replace_unique_texts(item, index);
            }
        }
        Value::Object(obj) => {
            for child in obj.values_mut() {
                match child {
                    Value::String(text) => {
                        if let Some(key) = index.get(text.as_str()) {
                            *text = key.clone();
                            replaced += 1;
                        }
                    }
                    other => replaced += replace_unique_texts(other, index),
                }
            }
        }
        _ => {}
    }
    replaced
}

/// Site-relative path a game language table is published at.
fn lang_file_path(lang: wf_cache::GameLang) -> String {
    format!("{}/{}", publish::LOCALE_DIR, lang.table_file_name())
}

/// A copy of the processed export with its text values replaced by the game's
/// internal language keys.
///
/// This is what makes the published data set language independent: the CN table
/// is only used to *find* the keys, and an empty language map then makes the
/// replacement fall back to the key itself. A client resolves those keys with
/// the game language table it selected.
///
/// Two passes run, because the wire map alone does not cover everything:
///
/// 1. per `(uniqueName, prop)`, the authoritative replacement;
/// 2. any remaining value whose text belongs to exactly one language key.
///
/// Values neither pass recognises are left untouched — they keep the CN text,
/// which is all that is available for them.
fn language_neutral_exports(
    pe: &PublicExports,
    wire_file: &std::path::Path,
    cn_table: &indexmap::IndexMap<String, String>,
) -> BizResult<PublicExports> {
    let mut neutral = pe.clone();

    // an empty table makes `replace_all` fall back to the internal language key
    let no_text = indexmap::IndexMap::new();
    let holder = export::LangHolder::new(wire_file, &no_text)
        .map_err(|e| BizError::custom(format!("failed to load the wire map: {e}")))?;
    let report = export::replace_all(&mut neutral, &holder);

    let index = unique_text_index(wire_file, cn_table);
    let mut by_text = 0;
    for value in neutral.values_mut() {
        by_text += replace_unique_texts(value, &index);
    }

    tracing::info!(
        "built a language neutral export: {} values keyed by item, {by_text} more by text, {} left as text",
        report.replaced,
        report.failures.len()
    );

    Ok(neutral)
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

        let no_cn = indexmap::IndexMap::new();
        let cn = deps
            .languages_for(wf_cache::GameLang::CnZh)
            .unwrap_or(&no_cn);
        let neutral = language_neutral_exports(
            deps.public_exports(),
            &state.deps.data_dir().join(WIRE_FILE),
            cn,
        )?;
        let mut bundle = build_bundle(&neutral, versions.as_ref());

        // Publish one table per game language; the client picks the one it needs
        // and resolves the language keys of the export with it.
        for lang in wf_cache::GameLang::ALL {
            let Some(table) = deps.languages_for(lang) else {
                tracing::warn!("no {} language table to publish", lang.id());
                continue;
            };
            if table.is_empty() {
                tracing::warn!("skipping the empty {} language table", lang.id());
                continue;
            }
            match serde_json::to_vec(table) {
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

    /// Write a wire map describing `(uniqueName, prop) -> language key`.
    fn write_wire_map(entries: &[(&str, &str, &str)]) -> std::path::PathBuf {
        let mut map: serde_json::Map<String, Value> = serde_json::Map::new();
        for (unique_name, prop, key) in entries {
            map.entry((*unique_name).to_owned())
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .unwrap()
                .insert((*prop).to_owned(), json!(key));
        }

        let dir = std::env::temp_dir().join("wf_api_data_tests");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("wire-{}.json", entries.len()));
        std::fs::write(&path, serde_json::to_vec(&map).unwrap()).unwrap();
        path
    }

    /// The published export must be language independent: CN text becomes the
    /// internal language key, and values without a key are left alone.
    #[test]
    fn neutral_exports_replace_text_with_internal_keys() {
        let wire = write_wire_map(&[(
            "/Lotus/Weapons/Braton",
            "name",
            "/Lotus/Language/Weapons/BratonName",
        )]);

        let mut pe: PublicExports = Default::default();
        pe.insert(
            "ExportWeapons".to_owned(),
            json!({ "ExportWeapons": [
                { "uniqueName": "/Lotus/Weapons/Braton", "name": "布拉丁", "description": "无键" },
                { "uniqueName": "/Lotus/Weapons/Unknown", "name": "也没有键" }
            ]}),
        );

        let neutral = language_neutral_exports(&pe, &wire, &indexmap::IndexMap::new()).unwrap();
        let items = neutral["ExportWeapons"]["ExportWeapons"]
            .as_array()
            .unwrap();

        assert_eq!(items[0]["name"], "/Lotus/Language/Weapons/BratonName");
        // no wire entry for the prop -> the incoming text is kept
        assert_eq!(items[0]["description"], "无键");
        assert_eq!(items[1]["name"], "也没有键");

        // the input is untouched, it is still needed by the server side
        assert_eq!(pe["ExportWeapons"]["ExportWeapons"][0]["name"], "布拉丁");
    }

    /// Text the wire map does not describe is still keyed when it belongs to
    /// exactly one language key, which is how nested values without their own
    /// `uniqueName` (relic rewards, recipe ingredients) are covered.
    #[test]
    fn neutral_exports_key_unmapped_text_by_unique_text() {
        let wire = write_wire_map(&[(
            "/Lotus/Weapons/Braton",
            "name",
            "/Lotus/Language/Weapons/BratonName",
        )]);
        let mut cn = indexmap::IndexMap::new();
        cn.insert(
            "/Lotus/Language/Weapons/BratonName".to_owned(),
            "布拉丁".to_owned(),
        );

        let mut pe: PublicExports = Default::default();
        pe.insert(
            "ExportRelics".to_owned(),
            json!({ "ExportRelics": [
                { "uniqueName": "/Lotus/Relic/A", "name": "亚希 A1 遗物",
                  "relicRewards": [ { "itemCount": 1, "name": "布拉丁" } ] }
            ]}),
        );

        let neutral = language_neutral_exports(&pe, &wire, &cn).unwrap();
        let relic = &neutral["ExportRelics"]["ExportRelics"][0];

        // a reward has no `uniqueName` of its own, the text is matched instead
        assert_eq!(
            relic["relicRewards"][0]["name"],
            "/Lotus/Language/Weapons/BratonName"
        );
        // a CN text no key claims is left alone
        assert_eq!(relic["name"], "亚希 A1 遗物");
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
        assert!(bundle.index.contains("ExportWeapons.json!00_"), "{}", bundle.index);
        assert!(bundle.index.contains("ExportRecipes.json!00_"), "{}", bundle.index);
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
