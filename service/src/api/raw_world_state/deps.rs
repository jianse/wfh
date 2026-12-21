//! deps api

use std::collections::HashMap;

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::extract::Query;
use axum::extract::State;
use axum::routing::delete;
use axum::routing::get;
use axum::routing::post;
use serde::Deserialize;
use serde::Serialize;

use crate::AppState;
use crate::api::BizError;
use crate::api::BizResponse;
use crate::api::BizResult;
use crate::api::Page;
use crate::api::RequireRoleLayer;
use crate::api::Role;
use crate::api::raw_world_state::parse::save_sortie_modifiers;
use wf_cache::GameLang;

/// router for deps management
///
/// The language *read* surface: full-text search over a game language table and
/// a key lookup. The tables are read from disk per request and released again —
/// they are not kept in memory, and there is no language administration API.
pub(crate) fn public_routes() -> Router<AppState> {
    Router::new()
        .route("/lang", get(get_lang_items))
        .route("/langs/search", get(search_langs))
        .route("/game_langs", get(list_game_langs))
}

pub(crate) fn authed_routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/reload", post(force_reload_deps))
        .route(
            "/sortie_modifiers",
            get(list_sortie_modifiers).post(add_new_sortie_modifier),
        )
        .route(
            "/sortie_modifiers/{id}",
            delete(remove_sortie_modifier)
                .layer(RequireRoleLayer::at_least(state.clone(), Role::Admin)),
        )
        .route("/wire/pending", get(list_wire_pending))
        .route(
            "/wire/resolve",
            post(resolve_wire).layer(RequireRoleLayer::at_least(state.clone(), Role::Admin)),
        )
        .route(
            "/wire/unclear",
            post(set_wire_unclear).layer(RequireRoleLayer::at_least(state.clone(), Role::Admin)),
        )
        .route(
            "/wire/entries",
            get(list_wire_entries)
                .post(set_wire_entry)
                .delete(delete_wire_entry)
                .layer(RequireRoleLayer::at_least(state, Role::Admin)),
        )
}

#[derive(Debug, Serialize, Deserialize)]
struct LangItem {
    unique_name: String,
    value: String,
}

impl From<(&String, &String)> for LangItem {
    fn from(value: (&String, &String)) -> Self {
        Self {
            unique_name: value.0.clone(),
            value: value.1.clone(),
        }
    }
}

/// Query parameters for language search.
#[derive(Debug, Deserialize)]
struct LangSearchQuery {
    q: String,
    /// game language to search in; defaults to the canonical WeGame Chinese one
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    page: u64,
    #[serde(default = "default_lang_page_size")]
    page_size: u64,
}

fn default_lang_page_size() -> u64 {
    20
}

/// Resolve the requested game language, defaulting to the canonical one.
fn wanted_lang(id: Option<&str>) -> BizResult<GameLang> {
    match id {
        None => Ok(GameLang::CnZh),
        Some(id) => GameLang::from_id(id)
            .ok_or_else(|| BizError::custom(format!("unknown game language {id}"))),
    }
}

/// Full-text search over a game language table (jieba tokenized).
///
/// The table and its search index are opened for this request only; nothing is
/// kept resident afterwards.
async fn search_langs(
    State(state): State<AppState>,
    Query(query): Query<LangSearchQuery>,
) -> BizResult<BizResponse<Page<LangItem>>> {
    let keyword = query.q.trim();
    if keyword.is_empty() || query.page_size == 0 {
        return Ok(BizResponse::ok_page(
            query.page,
            query.page_size,
            0,
            Vec::new(),
        ));
    }

    let lang = wanted_lang(query.lang.as_deref())?;
    // one read of the table, and the on-disk index is reused between searches
    let (table, indexes) = state.deps.language_index(lang)?;
    if table.is_empty() {
        return Err(BizError::custom(format!(
            "no {} language table on disk yet",
            lang.id()
        )));
    }
    let index = indexes
        .get(&(lang.id().to_owned(), table.len()))
        .ok_or_else(|| BizError::custom("language search index is not ready"))?;

    let offset = query.page.saturating_mul(query.page_size) as usize;
    let limit = query.page_size as usize;
    let (names, total) = index
        .search(keyword, offset, limit)
        .map_err(|e| BizError::custom(e.to_string()))?;

    let items = names
        .into_iter()
        .map(|unique_name| {
            let value = table.get(&unique_name).cloned().unwrap_or_default();
            LangItem { unique_name, value }
        })
        .collect();

    Ok(BizResponse::ok_page(
        query.page,
        query.page_size,
        total as u64,
        items,
    ))
}

/// Query parameters of the key lookup.
#[derive(Debug, Deserialize)]
struct LangKeysQuery {
    /// comma separated language keys
    names: String,
    /// game language to look the keys up in; defaults to the canonical one
    #[serde(default)]
    lang: Option<String>,
}

/// Get the texts of a list of language keys.
///
/// This is the language-neutral counterpart of reading a whole table: the
/// backend resolves exactly the keys a client asks for, reads the table for the
/// request and releases it again. A key without a text is `null`.
async fn get_lang_items(
    State(state): State<AppState>,
    Query(query): Query<LangKeysQuery>,
) -> BizResult<BizResponse<HashMap<String, Option<String>>>> {
    let lang = wanted_lang(query.lang.as_deref())?;
    let table = state.deps.language_table(lang)?;

    let mut res = HashMap::new();
    for name in query
        .names
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        res.insert(name.to_owned(), table.get(name).cloned());
    }

    Ok(BizResponse::ok_with(res))
}

/// list sortie modifiers
async fn list_sortie_modifiers(
    State(state): State<AppState>,
) -> BizResult<BizResponse<Vec<SortieModifier>>> {
    let deps = state.deps.deps.read().await;
    let modifiers = deps
        .sortie_modifiers
        .iter()
        .map(SortieModifier::from)
        .collect();
    Ok(BizResponse::ok_with(modifiers))
}

/// add new sortie modifier
async fn add_new_sortie_modifier(
    State(state): State<AppState>,
    Json(new_item): Json<SortieModifier>,
) -> BizResult<BizResponse> {
    // check if the modifier exists
    {
        let deps = state.deps.deps.read().await;

        // override the existing modifier is not allowed!
        if deps.sortie_modifiers.contains_key(&new_item.id) {
            return Err(BizError::custom(format!(
                "sortie modifier {} already exists",
                new_item.id
            )));
        }
    }

    // update the deps
    {
        let mut deps = state.deps.deps.write().await;
        deps.sortie_modifiers
            .insert(new_item.id.clone(), new_item.into());
    }

    // we should write sortie modifiers to file
    let deps = state.deps.deps.read().await;
    save_sortie_modifiers("data", &deps.sortie_modifiers)?;

    Ok(BizResponse::ok())
}

/// force reload the dependencies to parse the raw world state
async fn force_reload_deps(State(state): State<AppState>) -> BizResult<()> {
    state.deps.force_load_deps().await?;
    crate::data::publish_frontend_data(&state).await?;
    Ok(())
}

/// remove sortie modifier
async fn remove_sortie_modifier(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> BizResult<BizResponse> {
    let mut deps = state.deps.deps.write().await;
    deps.sortie_modifiers.shift_remove(&id);

    // we should write sortie modifiers to file
    save_sortie_modifiers("data", &deps.sortie_modifiers)?;

    Ok(BizResponse::ok())
}

#[derive(Debug, Deserialize, Serialize)]
struct SortieModifier {
    id: String,
    name: String,
    description: String,
    #[serde(default = "Default::default")]
    vars: HashMap<String, String>,
}

impl From<(&String, &super::parse::SortieModifier)> for SortieModifier {
    fn from(value: (&String, &super::parse::SortieModifier)) -> Self {
        Self {
            id: value.0.clone(),
            name: value.1.name.clone(),
            description: value.1.description.clone(),
            vars: value.1.vars.clone(),
        }
    }
}

impl From<SortieModifier> for super::parse::SortieModifier {
    fn from(value: SortieModifier) -> Self {
        Self {
            name: value.name,
            description: value.description,
            vars: value.vars,
        }
    }
}

/// Query parameters for the pending wire list.
#[derive(Debug, Deserialize)]
struct WirePendingQuery {
    #[serde(default)]
    q: String,
    /// filter by the "unclear" mark (`Some(true)` only unclear, `Some(false)`
    /// exclude unclear, `None` all)
    #[serde(default)]
    unclear: Option<bool>,
    #[serde(default)]
    page: u64,
    #[serde(default = "default_lang_page_size")]
    page_size: u64,
}

/// A pending wire entry as returned to the admin page.
#[derive(Debug, Serialize)]
struct WirePendingItem {
    unique_name: String,
    prop: String,
    raw: String,
    candidates: Vec<String>,
    /// why it is pending (`no_match`, `ambiguous`, ...)
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    /// marked "unclear": still listed, but sorted to the end
    unclear: bool,
}

/// A `(unique_name, prop)` pair marked as "unclear".
#[derive(Debug, Clone, Deserialize, Serialize)]
struct UnclearMark {
    unique_name: String,
    prop: String,
}

fn wire_pending_path(state: &AppState) -> std::path::PathBuf {
    state.deps.data_dir().join(export::PENDING_FILE)
}

fn wire_path(state: &AppState) -> std::path::PathBuf {
    state.deps.data_dir().join("wire.json")
}

fn wire_unclear_path(state: &AppState) -> std::path::PathBuf {
    state.deps.data_dir().join("wire_unclear.json")
}

fn load_wire_pending(state: &AppState) -> Vec<export::PendingEntry> {
    std::fs::read(wire_pending_path(state))
        .ok()
        .and_then(|buf| serde_json::from_slice(&buf).ok())
        .unwrap_or_default()
}

fn load_unclear_marks(state: &AppState) -> Vec<UnclearMark> {
    std::fs::read(wire_unclear_path(state))
        .ok()
        .and_then(|buf| serde_json::from_slice(&buf).ok())
        .unwrap_or_default()
}

fn save_unclear_marks(state: &AppState, marks: &[UnclearMark]) -> BizResult<()> {
    std::fs::write(
        wire_unclear_path(state),
        serde_json::to_string_pretty(marks)?,
    )?;
    Ok(())
}

/// A property whose value is a `|VAR|` template key (level stats / ModSet
/// stats), as opposed to a plain language key.
fn is_template_prop(prop: &str) -> bool {
    prop == "stats" || prop.contains(".stats.") || prop.starts_with("levelStats")
}

/// Check a manual key before it is written into `wire.json`.
///
/// A key must exist in the language table the wire map was generated against.
/// When the entry is still pending we also know its raw text, so a key whose
/// text does not reproduce that raw text is rejected — otherwise the next
/// regeneration would silently discard it.
fn validate_wire_key(
    state: &AppState,
    unique_name: &str,
    prop: &str,
    key: &str,
) -> BizResult<()> {
    let wire = export::load_wire_file(&wire_path(state))?;
    let lang_id = if wire.lang.is_empty() {
        "intl_zh"
    } else {
        wire.lang.as_str()
    };
    let lang = GameLang::from_id(lang_id).unwrap_or(GameLang::IntlZh);
    let table = state.deps.language_table(lang)?;
    if table.is_empty() {
        return Err(BizError::custom(format!(
            "language table {lang_id} is not available"
        )));
    }
    let Some(text) = table.get(key) else {
        return Err(BizError::custom(format!(
            "language key {key} is not in the {lang_id} language table"
        )));
    };

    let pending = load_wire_pending(state)
        .into_iter()
        .find(|entry| entry.unique_name == unique_name && entry.prop == prop);
    let Some(entry) = pending else {
        return Ok(());
    };

    if is_template_prop(prop) {
        let reproduces = match export::template::parse_template(text) {
            Some(parts) => export::template::match_parts(&parts, &entry.raw).is_some(),
            None => text == &entry.raw,
        };
        if !reproduces {
            return Err(BizError::custom(format!(
                "template {key} cannot reproduce the raw text"
            )));
        }
    }

    Ok(())
}

/// Write a manual decision into `wire.json` and clear its pending/unclear state.
fn apply_wire_mapping(
    state: &AppState,
    unique_name: &str,
    prop: &str,
    key: &str,
    validate: bool,
) -> BizResult<()> {
    let unique_name = unique_name.trim();
    let prop = prop.trim();
    let key = key.trim();
    if unique_name.is_empty() || prop.is_empty() || key.is_empty() {
        return Err(BizError::custom(
            "unique_name, prop and key are all required",
        ));
    }
    if key == "[?]" {
        return Err(BizError::custom("[?] is not a valid language key"));
    }

    if validate {
        validate_wire_key(state, unique_name, prop, key)?;
    }

    let path = wire_path(state);
    let mut wire = export::load_wire_map(&path).unwrap_or_default();
    wire.entry(unique_name.to_owned())
        .or_default()
        .insert(prop.to_owned(), key.to_owned());
    export::write_wire_map(&path, &wire)?;

    let rest: Vec<_> = load_wire_pending(state)
        .into_iter()
        .filter(|entry| !(entry.unique_name == unique_name && entry.prop == prop))
        .collect();
    std::fs::write(
        wire_pending_path(state),
        serde_json::to_string_pretty(&rest)?,
    )?;

    let marks: Vec<_> = load_unclear_marks(state)
        .into_iter()
        .filter(|mark| !(mark.unique_name == unique_name && mark.prop == prop))
        .collect();
    save_unclear_marks(state, &marks)?;

    Ok(())
}

/// One flattened row of `wire.json` for the manual editor.
#[derive(Debug, Serialize)]
struct WireEntryItem {
    unique_name: String,
    prop: String,
    key: String,
}

#[derive(Debug, Deserialize)]
struct WireEntriesQuery {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    page: Option<u64>,
    #[serde(default)]
    page_size: Option<u64>,
}

/// List the mappings currently written in `wire.json` so an administrator can
/// inspect and fix a non-pending / heuristic entry as well.
async fn list_wire_entries(
    State(state): State<AppState>,
    Query(query): Query<WireEntriesQuery>,
) -> BizResult<BizResponse<Page<WireEntryItem>>> {
    let keyword = query.q.unwrap_or_default().trim().to_lowercase();
    let page = query.page.unwrap_or(0);
    let page_size = query.page_size.unwrap_or(20).clamp(1, 200);

    let wire = export::load_wire_map(&wire_path(&state))?;
    let mut entries: Vec<WireEntryItem> = wire
        .into_iter()
        .flat_map(|(unique_name, props)| {
            props.into_iter().map(move |(prop, key)| WireEntryItem {
                unique_name: unique_name.clone(),
                prop,
                key,
            })
        })
        .filter(|entry| {
            keyword.is_empty()
                || entry.unique_name.to_lowercase().contains(&keyword)
                || entry.prop.to_lowercase().contains(&keyword)
                || entry.key.to_lowercase().contains(&keyword)
        })
        .collect();
    entries.sort_by(|a, b| {
        a.unique_name
            .cmp(&b.unique_name)
            .then_with(|| a.prop.cmp(&b.prop))
    });

    let total = entries.len() as u64;
    let items = entries
        .into_iter()
        .skip((page * page_size) as usize)
        .take(page_size as usize)
        .collect();

    Ok(BizResponse::ok_page(page, page_size, total, items))
}

#[derive(Debug, Deserialize)]
struct SetWireEntryRequest {
    unique_name: String,
    prop: String,
    key: String,
}

/// Set (or overwrite) a wire mapping manually.
async fn set_wire_entry(
    State(state): State<AppState>,
    Json(req): Json<SetWireEntryRequest>,
) -> BizResult<BizResponse> {
    apply_wire_mapping(
        &state,
        &req.unique_name,
        &req.prop,
        &req.key,
        true,
    )?;
    Ok(BizResponse::ok())
}

#[derive(Debug, Deserialize)]
struct DeleteWireEntryQuery {
    unique_name: String,
    prop: String,
}

/// Remove a manual wire mapping. A reload regenerates the pending entry if the
/// property still cannot be resolved automatically.
async fn delete_wire_entry(
    State(state): State<AppState>,
    Query(query): Query<DeleteWireEntryQuery>,
) -> BizResult<BizResponse> {
    let path = wire_path(&state);
    let mut wire = export::load_wire_map(&path)?;
    if let Some(props) = wire.get_mut(&query.unique_name) {
        props.remove(&query.prop);
        if props.is_empty() {
            wire.remove(&query.unique_name);
        }
    }
    export::write_wire_map(&path, &wire)?;

    let marks: Vec<_> = load_unclear_marks(&state)
        .into_iter()
        .filter(|mark| !(mark.unique_name == query.unique_name && mark.prop == query.prop))
        .collect();
    save_unclear_marks(&state, &marks)?;
    Ok(BizResponse::ok())
}

/// List the wire entries that could not be resolved automatically, for a manual
/// decision by an administrator. Entries marked "unclear" are sorted last.
async fn list_wire_pending(
    State(state): State<AppState>,
    Query(query): Query<WirePendingQuery>,
) -> BizResult<BizResponse<Page<WirePendingItem>>> {
    let keyword = query.q.trim().to_lowercase();
    let unclear: std::collections::HashSet<(String, String)> = load_unclear_marks(&state)
        .into_iter()
        .map(|mark| (mark.unique_name, mark.prop))
        .collect();

    let mut entries: Vec<WirePendingItem> = load_wire_pending(&state)
        .into_iter()
        .filter(|entry| {
            keyword.is_empty()
                || entry.unique_name.to_lowercase().contains(&keyword)
                || entry.prop.to_lowercase().contains(&keyword)
                || entry.raw.to_lowercase().contains(&keyword)
        })
        .map(|entry| {
            let unclear = unclear.contains(&(entry.unique_name.clone(), entry.prop.clone()));
            WirePendingItem {
                unique_name: entry.unique_name,
                prop: entry.prop,
                raw: entry.raw,
                candidates: entry.candidates,
                reason: entry.reason,
                unclear,
            }
        })
        .filter(|item| query.unclear.map_or(true, |want| item.unclear == want))
        .collect();

    // stable: unclear entries keep their relative order but move to the end
    entries.sort_by_key(|entry| entry.unclear);

    let total = entries.len() as u64;
    let page_size = query.page_size.max(1);
    let items = entries
        .into_iter()
        .skip((query.page * page_size) as usize)
        .take(page_size as usize)
        .collect();

    Ok(BizResponse::ok_page(query.page, page_size, total, items))
}

#[derive(Debug, Deserialize)]
struct ResolveWireRequest {
    unique_name: String,
    prop: String,
    key: String,
}

/// Resolve a pending wire entry: write the chosen language key into `wire.json`
/// (the generation seed) and drop the entry from the pending list.
///
/// The decision is applied on the next reload (`POST .../deps/reload`) or
/// service restart.
async fn resolve_wire(
    State(state): State<AppState>,
    Json(req): Json<ResolveWireRequest>,
) -> BizResult<BizResponse> {
    apply_wire_mapping(&state, &req.unique_name, &req.prop, &req.key, true)?;
    Ok(BizResponse::ok())
}

#[derive(Debug, Deserialize)]
struct SetUnclearRequest {
    unique_name: String,
    prop: String,
    unclear: bool,
}

/// Mark (or unmark) a pending entry as "unclear"; unclear entries are sorted to
/// the end of the list. The mark survives regeneration.
async fn set_wire_unclear(
    State(state): State<AppState>,
    Json(req): Json<SetUnclearRequest>,
) -> BizResult<BizResponse> {
    let mut marks = load_unclear_marks(&state);
    marks.retain(|mark| !(mark.unique_name == req.unique_name && mark.prop == req.prop));
    if req.unclear {
        marks.push(UnclearMark {
            unique_name: req.unique_name,
            prop: req.prop,
        });
    }
    save_unclear_marks(&state, &marks)?;
    Ok(BizResponse::ok())
}

/// One selectable game language, as advertised to the frontend picker.
#[derive(Debug, Serialize)]
struct GameLangItem {
    /// stable id, e.g. `intl_en`
    id: &'static str,
    /// human readable label, e.g. `国际服英文`
    label: &'static str,
    /// whether the table exists on disk and can be served
    available: bool,
    /// number of entries in the table (`0` when unavailable)
    entries: usize,
    /// published file name below the frontend data base
    file: String,
}

/// List the game languages a client can choose from.
///
/// The frontend renders its language picker from this and learns which
/// `{data base}/locale/lang*.json` files are actually published. Existence is
/// answered from the file system, so no language table has to be loaded.
async fn list_game_langs(
    State(state): State<AppState>,
) -> BizResult<BizResponse<Vec<GameLangItem>>> {
    let dir = state.deps.data_dir();

    let mut items = Vec::new();
    for lang in GameLang::ALL {
        let path = dir.join(lang.table_file_name());
        let available = std::fs::metadata(&path)
            .map(|m| m.len() > 0)
            .unwrap_or(false);
        items.push(GameLangItem {
            id: lang.id(),
            label: lang.label(),
            available,
            // the exact entry count would mean parsing the whole table; the
            // picker only needs to know whether the file is there
            entries: 0,
            file: lang.table_file_name(),
        });
    }

    Ok(BizResponse::ok_with(items))
}

#[cfg(test)]
mod tests {
    use super::is_template_prop;

    #[test]
    fn classifies_template_properties() {
        assert!(is_template_prop("stats"));
        assert!(is_template_prop("levelStats.0.stats.0"));
        assert!(is_template_prop("levelStats.0"));
        assert!(!is_template_prop("name"));
        assert!(!is_template_prop("description.0"));
    }
}
