pub mod error;
mod json_ops;
mod neutral;
pub mod template;
mod wire;

use crate::error::ExportError;
pub use crate::json_ops::*;
pub use crate::neutral::*;
pub use crate::template::PendingTemplate;
pub use crate::template::Template;
pub use crate::template::TemplateArgs;
pub use crate::template::TemplateGen;
pub use crate::template::TemplateTable;
pub use crate::wire::PENDING_FILE;
pub use crate::wire::PendingEntry;
pub use crate::wire::WIRE_VERSION;
pub use crate::wire::WireFile;
pub use crate::wire::WireGen;
pub use crate::wire::WireMap;
pub use crate::wire::generate;
pub use crate::wire::generate_with;
pub use crate::wire::load_pending_file;
pub use crate::wire::load_wire_file;
pub use crate::wire::load_wire_map;
pub use crate::wire::refresh_wire_file_for;
pub use crate::wire::write_pending_file;
pub use crate::wire::write_wire_file;
pub use crate::wire::write_wire_map;
use async_compression::tokio::bufread::LzmaDecoder;
use error::Result;
use indexmap::IndexMap;
use reqwest::Client;
use reqwest::StatusCode;
use reqwest::header::IF_MODIFIED_SINCE;
use reqwest::header::LAST_MODIFIED;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use time::UtcDateTime;
use time::format_description::well_known::Rfc2822;
use tokio::io::AsyncReadExt;
use tracing::debug;
use tracing::info;

/// Per-file version of the public export contents.
///
/// Keyed by the export file name listed in the public export index, *without*
/// the `!{tag}_{hash}` suffix (e.g. `ExportWeapons_zh.json`). The value is that
/// file's HTTP `Last-Modified` header, usable as a client-side sync version.
pub type VersionMap = HashMap<String, String>;

/// File the per-file versions are persisted to inside the cache directory.
const VERSION_FILE: &str = "versions.json";

/// Base URL of the public export manifests.
const MANIFEST_BASE_URL: &str = "https://content.warframe.com/PublicExport/Manifest/";

/// Default origin base URL of the public export index.
const DEFAULT_ORIGIN_BASE_URL: &str = "https://origin.warframe.com";

/// Default base URL of the public export manifests.
const DEFAULT_MANIFEST_BASE_URL: &str = MANIFEST_BASE_URL;

pub struct PubExportFetcher<'c> {
    cache_dir: PathBuf,
    client: &'c Client,
    origin_base: String,
    content_base: String,
}

impl<'a> PubExportFetcher<'a> {
    pub fn new<P: AsRef<Path>>(client: &'a Client, cache_dir: P) -> Self {
        Self {
            cache_dir: cache_dir.as_ref().to_path_buf(),
            client,
            origin_base: DEFAULT_ORIGIN_BASE_URL.to_owned(),
            content_base: DEFAULT_MANIFEST_BASE_URL.to_owned(),
        }
    }

    /// Point the fetcher at another server (used by tests and mirrors).
    ///
    /// `origin_base` is the host serving `PublicExport/index_zh.txt.lzma`;
    /// `content_base` is the prefix the per-file manifests are requested from.
    pub fn with_base_urls(
        mut self,
        origin_base: impl Into<String>,
        content_base: impl Into<String>,
    ) -> Self {
        self.origin_base = origin_base.into();
        self.content_base = content_base.into();
        self
    }
    fn load_cache_item(&self, name: &str) -> Result<Option<serde_json::Value>> {
        let path = self.cache_dir.join(name);
        if path.exists() {
            let content = std::fs::read_to_string(path)?;
            return Ok(Some(serde_json::from_str(&content)?));
        }

        Ok(None)
    }

    // #[instrument(skip_all)]
    async fn fetch_index(&self) -> Result<String> {
        let url = format!("{}/PublicExport/index_zh.txt.lzma", self.origin_base);
        let resp = self
            .client
            .get(url)
            .timeout(Duration::from_secs(10))
            .send()
            .await?;

        let lm_str = resp.headers().get(LAST_MODIFIED).unwrap().to_str()?;
        let t = UtcDateTime::parse(lm_str, &Rfc2822)?;

        let bytes = resp.bytes().await?;
        let mut txt = LzmaDecoder::new(bytes.as_ref());
        let mut buf = Vec::new();
        txt.read_to_end(&mut buf).await?;
        let content = String::from_utf8(buf)?;

        let index_dir = self.cache_dir.join("index");
        std::fs::create_dir_all(&index_dir)?;

        std::fs::write(index_dir.join("index.txt"), &content)?;
        std::fs::write(
            index_dir.join(format!("index_{}.txt", t.unix_timestamp())),
            &content,
        )?;
        info!("index_zh.txt.lzma downloaded");
        Ok(content)
    }

    fn versions_path(&self) -> PathBuf {
        self.cache_dir.join(VERSION_FILE)
    }

    /// Load the persisted per-file versions.
    pub fn load_versions(&self) -> VersionMap {
        std::fs::read_to_string(self.versions_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save_versions(&self, versions: &VersionMap) -> Result<()> {
        if !self.cache_dir.exists() {
            std::fs::create_dir_all(&self.cache_dir)?;
        }
        std::fs::write(
            self.versions_path(),
            serde_json::to_string_pretty(versions)?,
        )?;
        Ok(())
    }

    /// Download an export file and return its JSON together with its
    /// `Last-Modified` version.
    ///
    /// When a cached copy and its version are known an `If-Modified-Since`
    /// conditional request is issued, so an unchanged remote (HTTP 304) is not
    /// downloaded again and the version is preserved.
    async fn get_json_with_version(
        &self,
        part: &str,
        known_version: Option<&str>,
    ) -> Result<(serde_json::Value, Option<String>)> {
        let url = format!("{}{part}", self.content_base);

        if let (Some(cached), Some(version)) = (self.load_cache_item(part)?, known_version) {
            let resp = self
                .client
                .get(&url)
                .timeout(Duration::from_secs(20))
                .header(IF_MODIFIED_SINCE, version)
                .send()
                .await?;

            if resp.status() == StatusCode::NOT_MODIFIED {
                debug!("{part} not modified ({version})");
                return Ok((cached, Some(version.to_owned())));
            }

            return self.store_json(part, resp.error_for_status()?).await;
        }

        let resp = self
            .client
            .get(&url)
            .timeout(Duration::from_secs(20))
            .send()
            .await?
            .error_for_status()?;
        self.store_json(part, resp).await
    }

    async fn store_json(
        &self,
        part: &str,
        resp: reqwest::Response,
    ) -> Result<(serde_json::Value, Option<String>)> {
        let version = resp
            .headers()
            .get(LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);

        let json: serde_json::Value = resp.json().await?;
        self.write_cache(part, &json)?;
        debug!("{part} downloaded");
        Ok((json, version))
    }

    fn write_cache(&self, part: &str, data: &serde_json::Value) -> Result<()> {
        if !self.cache_dir.exists() {
            std::fs::create_dir_all(&self.cache_dir)?;
        }
        let path = self.cache_dir.join(part);
        std::fs::write(path, serde_json::to_string_pretty(&data)?)?;
        Ok(())
    }

    /// Fetch every public export file, returning the data plus, per file, its
    /// `Last-Modified` version.
    ///
    /// Versions are also persisted to `<cache_dir>/versions.json`, so a client
    /// can compare them on the next sync and skip unchanged files.
    pub async fn fetch_all_with_versions(&self) -> Result<(PublicExports, VersionMap)> {
        let index = self.fetch_index().await?;
        let mut versions = self.load_versions();
        let mut res = HashMap::new();

        for (cat, name) in to_category_map(&index).iter() {
            // version keys never include the `!{tag}_{hash}` suffix
            let key = logical_name(name);
            let known = versions.get(key).cloned();
            let (json, version) = self.get_json_with_version(name, known.as_deref()).await?;
            if let Some(version) = version {
                versions.insert(key.to_owned(), version);
            }
            res.insert(cat.to_string(), json);
        }

        self.save_versions(&versions)?;
        Ok((res, versions))
    }

    pub async fn fetch_all(&self) -> Result<PublicExports> {
        Ok(self.fetch_all_with_versions().await?.0)
    }

    pub fn load_from_cache(&self) -> Result<PublicExports> {
        let mut res = HashMap::new();
        let index_path = self.cache_dir.join("index/index.txt");

        let index = std::fs::read_to_string(index_path)?;
        for (cat, name) in to_category_map(&index).iter() {
            // version keys never include the `!{tag}_{hash}` suffix
            // let key = logical_name(name);
            let json = self
                .load_cache_item(name)?
                .ok_or(ExportError::CacheNotAvaliable)?;

            res.insert(cat.to_string(), json);
        }
        Ok(res)
    }
}

/// The logical file name of an index entry, without the `!{tag}_{hash}` suffix.
///
/// e.g. `ExportWeapons_zh.json!00_AbC...` -> `ExportWeapons_zh.json`.
fn logical_name(name: &str) -> &str {
    name.split(['!', '?']).next().unwrap_or(name)
}

fn to_category_map(s: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in s.lines() {
        let cat = name_to_category(line);
        map.insert(cat, line.to_string());
    }
    map
}

/// Derive the export category (e.g. `Weapons`) from an index file name
/// (e.g. `ExportWeapons_zh.json`).
pub fn name_to_category(name: &str) -> String {
    let cat = name.replace("Export", "").replace("_zh", "");

    let i = cat.find(".json");
    match i {
        None => cat,
        Some(idx) => cat[..idx].to_string(),
    }
}
pub fn build_manifest_map(json: &serde_json::Value) -> Result<HashMap<String, String>> {
    let mfl = get_array(json, "Manifest")?;
    let mut map = HashMap::new();
    for item in mfl {
        let unique_name = get_str(item, "uniqueName")?;
        let name = get_str(item, "textureLocation")?;
        map.insert(unique_name.to_string(), name.to_string());
    }
    Ok(map)
}

#[derive(Debug, Serialize)]
pub struct ReIndex {
    pub category: String,
    pub prop: String,
    pub index: usize,
}

pub type ReverseMap = HashMap<String, ReIndex>;
pub type PublicExports = HashMap<String, serde_json::Value>;

/// Write every category of a processed export to `dir/<category>.json`.
pub fn save_all<P: AsRef<Path>>(pe: &PublicExports, dir: P) -> Result<()> {
    let dir = dir.as_ref();
    std::fs::create_dir_all(dir)?;
    for (cat, json) in pe {
        let path = dir.join(format!("{cat}.json"));
        std::fs::write(path, serde_json::to_string_pretty(json)?)?;
    }
    info!("{} files saved", pe.len());
    Ok(())
}

// pub struct PublicEx {
//     cache_dir: PathBuf,
//     data: HashMap<String, serde_json::Value>,

// }

// impl PublicEx {

// }

pub struct PE<'c, 'l> {
    cache_dir: PathBuf,
    client: &'c Client,
    wire_file: PathBuf,
    lang_map: &'l IndexMap<String, String>,
    /// Language table used for the wire cross-reference. Defaults to `lang_map`
    /// when unset; set it to the international Chinese table so the wire keys
    /// line up with the (international) public export.
    wire_lang: Option<&'l IndexMap<String, String>>,
    /// Stable id of the cross-reference language (`cn_zh`, `intl_zh`, ...),
    /// recorded in the wire file.
    wire_lang_id: &'static str,
    /// The remaining game language tables. A template that is missing from one
    /// of them is not used, because a client could not resolve it there.
    wire_other_langs: &'l [&'l IndexMap<String, String>],
    /// Regenerate the wire file from the fetched export before transforming it.
    refresh_wire: bool,
    /// Optional mirror/origin bases for the export fetch (tests).
    export_origin_base: Option<String>,
    export_content_base: Option<String>,
}
impl<'c, 'l> PE<'c, 'l> {
    pub fn new<P1: AsRef<Path>, P2: AsRef<Path>>(
        client: &'c Client,
        cache_dir: P1,
        wire_file: P2,
        lang_map: &'l IndexMap<String, String>,
    ) -> Self {
        PE {
            client,
            cache_dir: cache_dir.as_ref().to_path_buf(),
            wire_file: wire_file.as_ref().to_path_buf(),
            lang_map,
            wire_lang: None,
            wire_lang_id: "intl_zh",
            wire_other_langs: &[],
            refresh_wire: false,
            export_origin_base: None,
            export_content_base: None,
        }
    }

    /// Override the public export endpoints (for tests / mirrors).
    pub fn with_export_base_urls(
        mut self,
        origin_base: impl Into<String>,
        content_base: impl Into<String>,
    ) -> Self {
        self.export_origin_base = Some(origin_base.into());
        self.export_content_base = Some(content_base.into());
        self
    }

    fn fetcher(&self) -> PubExportFetcher<'_> {
        let mut fetcher = PubExportFetcher::new(self.client, &self.cache_dir);
        if let (Some(origin), Some(content)) = (&self.export_origin_base, &self.export_content_base)
        {
            fetcher = fetcher.with_base_urls(origin.clone(), content.clone());
        }
        fetcher
    }

    /// Use a different language table for the wire cross-reference than for the
    /// text replacement (`lang_map`).
    pub fn with_wire_lang(mut self, wire_lang: Option<&'l IndexMap<String, String>>) -> Self {
        self.wire_lang = wire_lang;
        self
    }

    /// Identify the cross-reference language and hand over the remaining game
    /// language tables (see [`PE::wire_other_langs`]).
    pub fn with_wire_langs(
        mut self,
        lang_id: &'static str,
        others: &'l [&'l IndexMap<String, String>],
    ) -> Self {
        self.wire_lang_id = lang_id;
        self.wire_other_langs = others;
        self
    }

    /// Regenerate the wire file (seeded by its current content) from the freshly
    /// fetched export + language table before replacing any text.
    pub fn with_wire_refresh(mut self, refresh: bool) -> Self {
        self.refresh_wire = refresh;
        self
    }

    pub async fn fetch_transform_all(&self) -> Result<(PublicExports, ReverseMap)> {
        let (data, reverse_map, _pending) = self.fetch_transform_all_with_report().await?;
        Ok((data, reverse_map))
    }

    /// Fetch the latest public export and transform it; see
    /// [`PE::transform_fetched`] for the pure part.
    pub async fn fetch_transform_all_with_report(
        &self,
    ) -> Result<(PublicExports, ReverseMap, Vec<crate::PendingEntry>)> {
        let pe = self.fetcher().fetch_all().await?;
        self.transform_fetched(pe)
    }

    /// Transform an already-fetched public export.
    ///
    /// This is the network-free entry point: callers that already have the
    /// export (tests, mirrors, a cached copy) can exercise the whole wire +
    /// neutral pipeline without touching the network.
    pub fn transform_fetched(
        &self,
        mut pe: PublicExports,
    ) -> Result<(PublicExports, ReverseMap, Vec<crate::PendingEntry>)> {
        // The wire cross-reference and the template lookup must use the very
        // same language table, otherwise a template key could refer to text that
        // does not exist in the extraction table.
        let template_lang = self.wire_lang.unwrap_or(self.lang_map);
        let pending_path = self.wire_file.with_file_name(wire::PENDING_FILE);

        let mut pending = if self.refresh_wire {
            wire::refresh_wire_file_for(
                &pe,
                template_lang,
                self.wire_lang_id,
                self.wire_other_langs,
                &self.wire_file,
            )?
            .pending
        } else {
            wire::load_pending_file(&pending_path)?
        };

        let wire_file = wire::load_wire_file(&self.wire_file)?;
        let lang: HashMap<String, String> = template_lang
            .iter()
            .map(|(key, text)| (key.clone(), text.clone()))
            .collect();
        let replacer = neutral::PeReplacer::new()
            .with_wire_map(wire_file.fields)
            .with_lang(lang);

        let (reverse_map, not_found) = neutral::export_to_neutral(&mut pe, &replacer)?;
        pending.extend(not_found.into_pending_entries());

        let mut seen = std::collections::HashSet::new();
        pending.retain(|entry| seen.insert((entry.unique_name.clone(), entry.prop.clone())));
        wire::write_pending_file(&pending_path, &pending)?;

        Ok((pe, reverse_map, pending))
    }

    /// Fetch the latest public export together with the per-file versions
    /// (each file's `Last-Modified`).
    pub async fn fetch_all_with_versions(&self) -> Result<(PublicExports, VersionMap)> {
        self.fetcher().fetch_all_with_versions().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber;

    fn init_logger() {
        let _t = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .try_init();
    }

    fn load_lang_map() -> eyre::Result<IndexMap<String, String>> {
        let lang_map = std::fs::read("../data/lang.json")?;
        let lang_map: IndexMap<String, String> = serde_json::from_slice(&lang_map)?;
        Ok(lang_map)
    }

    /// A mock HTTP server can replace the public export content host; the
    /// version header and cache write are still exercised.
    #[tokio::test]
    async fn fetches_a_manifest_from_a_mock_content_base() -> eyre::Result<()> {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("GET", "/ExportWeapons_zh.json")
            .with_status(200)
            .with_header("last-modified", "Wed, 09 Dec 2026 02:43:03 GMT")
            .with_header("content-type", "application/json")
            .with_body(r#"{"ExportWeapons":[]}"#)
            .create_async()
            .await;

        let tmp = tempfile::tempdir()?;
        let client = reqwest::Client::new();
        let fetcher = PubExportFetcher::new(&client, tmp.path()).with_base_urls(
            "http://unused.invalid",
            format!("{}/", server.url()),
        );

        let (json, version) = fetcher
            .get_json_with_version("ExportWeapons_zh.json", None)
            .await?;
        assert_eq!(json["ExportWeapons"], serde_json::json!([]));
        assert_eq!(version.as_deref(), Some("Wed, 09 Dec 2026 02:43:03 GMT"));
        mock.assert_async().await;
        assert!(tmp.path().join("ExportWeapons_zh.json").is_file());
        Ok(())
    }

    /// The whole wire + neutral pipeline can run on a tiny synthetic export in
    /// a temporary directory, without network or repository caches.
    #[test]
    fn transforms_a_small_fixture_offline() -> eyre::Result<()> {
        let tmp = tempfile::tempdir()?;
        let wire_file = tmp.path().join("wire.json");
        let lang: IndexMap<String, String> = IndexMap::from([(
            "/Lotus/Language/Upgrades/WeaponDamage".to_owned(),
            "|val|% 伤害".to_owned(),
        )]);
        let pe = serde_json::from_value::<PublicExports>(serde_json::json!({
            "Upgrades": {
                "ExportUpgrades": [{
                    "uniqueName": "/Lotus/Upgrades/Mods/Rifle/Damage",
                    "name": "膛线",
                    "levelStats": [{ "stats": ["+15% 伤害"] }]
                }],
                "ExportAvionics": [],
                "ExportFocusUpgrades": [],
                "ExportModSet": []
            }
        }))?;

        let client = reqwest::Client::new();
        let transformer = PE::new(&client, tmp.path(), &wire_file, &lang).with_wire_refresh(true);
        let (pe, _reverse, pending) = transformer.transform_fetched(pe)?;

        let stat = &pe["Upgrades"]["ExportUpgrades"][0]["levelStats"][0]["stats"][0];
        assert_eq!(stat["template"], "/Lotus/Language/Upgrades/WeaponDamage");
        assert_eq!(stat["args"]["val"], "+15");
        // the unmapped name is reported instead of silently disappearing
        assert!(pending.iter().any(|entry| entry.prop == "name"));
        Ok(())
    }

    #[tokio::test]
    #[ignore = "network: downloads the public export from Warframe CDN"]
    async fn test_fetch() -> eyre::Result<()> {
        init_logger();
        let client = reqwest::Client::new();
        let lang_map = load_lang_map()?;
        // The public export is the international one, so the wire cross-reference
        // uses the international Chinese table, like the service does.
        let wire_lang = match std::fs::read("../data/lang.intl_zh.json") {
            Ok(buf) => Some(serde_json::from_slice::<IndexMap<String, String>>(&buf)?),
            Err(_) => None,
        };
        let pe = PE::new(&client, "../cache", "../data/wire.json", &lang_map)
            .with_wire_refresh(true)
            .with_wire_lang(wire_lang.as_ref())
            .with_wire_langs("intl_zh", &[]);
        let (data, idx) = pe.fetch_transform_all().await?;

        save_all(&data, "../out")?;

        std::fs::write("../out/rindex.json", serde_json::to_string_pretty(&idx)?)?;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "network"]
    async fn test_fetch_versions() -> eyre::Result<()> {
        init_logger();
        let client = reqwest::Client::new();
        let fetcher = PubExportFetcher::new(&client, "../cache");
        let (_data, versions) = fetcher.fetch_all_with_versions().await?;

        println!("{} export files", versions.len());
        for (file, version) in versions.iter().take(5) {
            println!("{file} -> {version}");
        }
        assert!(!versions.is_empty());
        Ok(())
    }

    #[test]
    fn test_load_lang() -> eyre::Result<()> {
        init_logger();
        // let _lang_map = load_lang_map()?;
        Ok(())
    }

    /// The whole transform, driven by the export and language tables already on
    /// disk: the wire file is regenerated (field map + template keys) and the
    /// interpolated effect lines come out language neutral.
    #[test]
    #[ignore = "reads the cached export + language tables"]
    fn neutralises_a_cached_export_offline() -> eyre::Result<()> {
        use std::collections::HashMap;
        use std::path::PathBuf;

        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../");
        let read_table = |name: &str| -> eyre::Result<IndexMap<String, String>> {
            Ok(serde_json::from_slice(&std::fs::read(
                dir.join("data").join(name),
            )?)?)
        };
        let intl_zh = read_table("lang.intl_zh.json")?;
        let intl_en = read_table("lang.intl_en.json")?;

        // a stand-in for the fetched export: the cached files by category
        let mut pe: PublicExports = HashMap::new();
        for entry in std::fs::read_dir(dir.join("cache"))? {
            let path = entry?.path();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            let Some((file, _)) = name.split_once('!') else {
                continue;
            };
            let Some(cat) = file.strip_prefix("Export").and_then(|f| {
                f.strip_suffix("_zh.json")
                    .or_else(|| f.strip_suffix(".json"))
            }) else {
                continue;
            };
            // several cached versions may exist; the last one read wins
            pe.insert(
                cat.to_owned(),
                serde_json::from_slice(&std::fs::read(&path)?)?,
            );
        }
        assert!(pe.contains_key("Upgrades"), "no cached Upgrades export");

        let out = std::env::temp_dir().join("wf-export-neutral-test");
        std::fs::create_dir_all(&out)?;
        let wire_file = out.join("wire.json");
        let _ = std::fs::remove_file(&wire_file);
        let _ = std::fs::remove_file(out.join(crate::PENDING_FILE));

        let generated =
            wire::refresh_wire_file_for(&pe, &intl_zh, "intl_zh", &[&intl_en], &wire_file)?;
        let wire = wire::load_wire_file(&wire_file)?;
        assert!(!wire.fields.is_empty(), "the field map should not be empty");
        assert_eq!(wire.lang, "intl_zh");
        println!(
            "wire: {} fields, {} pending",
            wire.fields.len(),
            generated.pending.len()
        );

        let lang: HashMap<String, String> = intl_zh
            .iter()
            .map(|(key, text)| (key.clone(), text.clone()))
            .collect();
        let replacer = crate::neutral::PeReplacer::new()
            .with_wire_map(wire.fields.clone())
            .with_lang(lang);
        let (reverse_map, not_found) = crate::neutral::export_to_neutral(&mut pe, &replacer)?;
        assert!(!reverse_map.is_empty(), "the reverse index should be built");

        // mod effect lines are now `{template, args}`
        let mut neutral = 0usize;
        let mut leftover = 0usize;
        for item in pe["Upgrades"]["ExportUpgrades"].as_array().unwrap() {
            for level in item["levelStats"].as_array().into_iter().flatten() {
                for stat in level["stats"].as_array().into_iter().flatten() {
                    if stat.get("template").is_some() {
                        neutral += 1;
                    } else {
                        leftover += 1;
                    }
                }
            }
        }
        println!(
            "{} stat lines neutral ({neutral} converted, {leftover} left as text), {} pending",
            neutral + leftover,
            not_found.len()
        );
        assert!(neutral > 0, "no stat line was turned into a template");
        assert!(
            serde_json::to_string(&pe["Upgrades"]["ExportUpgrades"])
                .unwrap()
                .contains("\"template\""),
            "the upgrade category should carry neutral effect lines"
        );
        Ok(())
    }
}
