//! Turn a language-specific public export into a language neutral one.
//!
//! The transform is driven by the wire map: every translatable property is
//! addressed by `(uniqueName, property path)` and points at a language key. A
//! plain property becomes that key; an interpolated property (`levelStats`,
//! `stats`, ...) becomes `{ "template": <key>, "args": { ... } }`, where the
//! arguments are extracted from the observed text with the *template* of the
//! language table.
//!
//! The language table is only needed while the transform runs: it is passed in
//! through [`Replacer`], used to look up and parse templates, and dropped with
//! the replacer afterwards.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Deref;
use std::ops::DerefMut;
use std::path::Path;

use indexmap::IndexMap;
use indexmap::IndexSet;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use crate::PublicExports;
use crate::Result;
use crate::ReverseMap;
use crate::WireMap;
use crate::build_manifest_map;
use crate::path;
use crate::path_mut;
use crate::template::Part;
use crate::template::match_parts;
use crate::template::parse_template;

use customs::process_customs;
use drones::process_drones;
use flavour::process_flavour;
use fusion_bundles::process_fusion_bundles;
use gear::process_gear;
use keys::process_keys;
use recipes::process_recipes;
use regions::process_regions;
use relic_arcane::process_relic_arcane;
use resources::process_resources;
use sentinels::process_sentinels;
use sortie_rewards::process_sortie_rewards;
use upgrades::process_upgrades;
use warframes::process_warframes;
use weapons::process_weapons;

mod customs;
mod drones;
mod flavour;
mod fusion_bundles;
mod gear;
mod keys;
mod recipes;
mod regions;
mod relic_arcane;
mod resources;
mod sentinels;
mod sortie_rewards;
mod upgrades;
mod warframes;
mod weapons;

/// The placeholder an older generator wrote for "no language key".
const LEGACY_NO_KEY: &str = "[?]";

/// Run every category processor and return the reverse index and the entries
/// that could not be neutralized.
pub fn export_to_neutral(
    pe: &mut PublicExports,
    replacer: &impl Replacer,
) -> Result<(ReverseMap, NotFoundMap)> {
    // Manifest contains all the images; a partial export (tests) may omit it.
    let mf_kv = match pe.get("Manifest") {
        Some(mf) => build_manifest_map(mf)?,
        None => HashMap::new(),
    };

    // a map holds the reverse index
    let mut reverse_map = HashMap::new();

    if let Some(customs) = pe.get_mut("Customs") {
        process_customs(customs, &mf_kv, replacer, &mut reverse_map)?;
    }

    if let Some(drones) = pe.get_mut("Drones") {
        process_drones(drones, &mf_kv, replacer, &mut reverse_map)?;
    }

    // TODO: missing some title names
    if let Some(flavour) = pe.get_mut("Flavour") {
        process_flavour(flavour, &mf_kv, replacer, &mut reverse_map)?;
    }

    if let Some(fusion_bundles) = pe.get_mut("FusionBundles") {
        process_fusion_bundles(fusion_bundles, &mf_kv, replacer, &mut reverse_map)?;
    }

    if let Some(gear) = pe.get_mut("Gear") {
        process_gear(gear, &mf_kv, replacer, &mut reverse_map)?;
    }

    if let Some(keys) = pe.get_mut("Keys") {
        process_keys(keys, &mf_kv, replacer, &mut reverse_map)?;
    }

    if let Some(regions) = pe.get_mut("Regions") {
        process_regions(regions, replacer, &mut reverse_map)?;
    }

    if let Some(resources) = pe.get_mut("Resources") {
        process_resources(resources, &mf_kv, replacer, &mut reverse_map)?;
    }

    if let Some(sentinels) = pe.get_mut("Sentinels") {
        process_sentinels(sentinels, &mf_kv, replacer, &mut reverse_map)?;
    }

    // process sortieRewards
    if let Some(sortie_rewards) = pe.get_mut("SortieRewards") {
        process_sortie_rewards(sortie_rewards, &mf_kv, replacer, &mut reverse_map)?;
    }

    if let Some(upgrades) = pe.get_mut("Upgrades") {
        process_upgrades(upgrades, &mf_kv, replacer, &mut reverse_map)?;
    }

    if let Some(warframes) = pe.get_mut("Warframes") {
        process_warframes(warframes, &mf_kv, replacer, &mut reverse_map)?;
    }

    if let Some(weapons) = pe.get_mut("Weapons") {
        process_weapons(weapons, &mf_kv, replacer, &mut reverse_map)?;
    }

    process_recipes(pe, &mf_kv, &mut reverse_map)?;

    // process relic arcane
    process_relic_arcane(pe, &mf_kv, replacer, &mut reverse_map)?;

    Ok((reverse_map, replacer.take_not_found_map()))
}

pub trait Replacer {
    /// Replace the property at `property` with its language key.
    fn replace(&self, obj: &mut Value, key: &str, property: &str, nfi: &mut Option<NotFoundItem>);

    fn replace_weapon_noise(&self, obj: &mut Value, property: &str);

    fn replace_weapon_trigger(&self, obj: &mut Value, property: &str);

    /// The language key of a plain property, or `None` when it is not mapped.
    fn get_key(&self, key: &str, property: &str) -> Option<&String>;

    /// The template key of an interpolated property, when both the wire map and
    /// the language table know it.
    fn get_template(&self, key: &str, property: &str) -> Option<&String>;

    /// Extract the arguments a template substituted into `raw`.
    ///
    /// Returns `Err` when the template can not reproduce `raw`; the caller
    /// records the property instead of aborting the whole transform.
    fn extract_vars(
        &self,
        template_key: &str,
        raw: &str,
    ) -> std::result::Result<HashMap<String, String>, String>;

    fn record_not_found(&self, key: &str, not_found: NotFoundItem);

    fn take_not_found_map(&self) -> NotFoundMap;

    fn borrow_lang(&self) -> &HashMap<String, String>;
}

#[derive(Debug, Default, Serialize)]
pub struct NotFoundMap(pub IndexMap<String, NotFoundItem>);

impl Deref for NotFoundMap {
    type Target = IndexMap<String, NotFoundItem>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for NotFoundMap {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[derive(Debug, Default, Serialize)]
pub struct NotFoundItem {
    pub obj: Option<Value>,
    pub props: IndexSet<String>,
    /// raw text recorded by the replacer when it failed to map a property
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub raws: IndexMap<String, String>,
}

impl NotFoundMap {
    /// Flatten the diagnostic map into the pending-entry format used by the
    /// admin page (one entry per missing property).
    pub fn into_pending_entries(self) -> Vec<crate::PendingEntry> {
        let mut out = Vec::new();
        for (unique_name, item) in self.0 {
            let obj = item.obj;
            for prop in item.props {
                let raw = item
                    .raws
                    .get(&prop)
                    .cloned()
                    .or_else(|| {
                        obj.as_ref()
                            .and_then(|obj| path(obj, &prop))
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    })
                    .unwrap_or_else(|| prop.clone());
                out.push(crate::PendingEntry {
                    unique_name: unique_name.clone(),
                    prop,
                    raw,
                    candidates: Vec::new(),
                    reason: None,
                });
            }
        }
        out
    }
}

pub struct PeReplacer {
    lang: HashMap<String, String>,
    wire_map: WireMap,
    not_found_map: RefCell<NotFoundMap>,
    /// parsed templates, keyed by their language key
    template_parts: RefCell<HashMap<String, Option<Vec<Part>>>>,
}

impl Replacer for PeReplacer {
    fn replace(&self, obj: &mut Value, key: &str, property: &str, nfi: &mut Option<NotFoundItem>) {
        let Some(v) = path_mut(obj, property) else {
            return;
        };
        if let Some(ik) = self.get_key(key, property) {
            *v = json!(ik);
        } else {
            let raw = v.as_str().map(str::to_owned);
            let n = nfi.get_or_insert_default();
            n.props.insert(property.to_owned());
            if let Some(raw) = raw {
                n.raws.insert(property.to_owned(), raw);
            }
        }
    }

    fn replace_weapon_noise(&self, obj: &mut Value, property: &str) {
        self.replace_synthetic(obj, property, "weapon_noise");
    }

    fn replace_weapon_trigger(&self, obj: &mut Value, property: &str) {
        self.replace_synthetic(obj, property, "weapon_trigger");
    }

    fn get_template(&self, key: &str, property: &str) -> Option<&String> {
        let template_key = self.get_key(key, property)?;
        self.lang.contains_key(template_key).then_some(template_key)
    }

    fn extract_vars(
        &self,
        template_key: &str,
        raw: &str,
    ) -> std::result::Result<HashMap<String, String>, String> {
        let template = self
            .lang
            .get(template_key)
            .ok_or_else(|| format!("template {template_key} is missing from the language table"))?;

        let parts = {
            let mut cache = self.template_parts.borrow_mut();
            cache
                .entry(template_key.to_owned())
                .or_insert_with(|| parse_template(template))
                .clone()
        };

        let Some(parts) = parts else {
            // a plain text key (no placeholders) is a valid template with no vars
            return if template == raw {
                Ok(HashMap::new())
            } else {
                Err(format!(
                    "template {template_key} is not interpolated and differs from {raw:?}"
                ))
            };
        };

        let args = match_parts(&parts, raw)
            .ok_or_else(|| format!("template {template_key} can not reproduce {raw:?}"))?;
        Ok(args
            .into_iter()
            .filter_map(|(name, value)| {
                value
                    .as_str()
                    .map(|value| (name, value.to_owned()))
            })
            .collect())
    }

    fn get_key(&self, key: &str, property: &str) -> Option<&String> {
        self.wire_map
            .get(key)
            .and_then(|item| item.get(property))
            .filter(|key| key.as_str() != LEGACY_NO_KEY)
    }

    fn record_not_found(&self, key: &str, not_found: NotFoundItem) {
        let mut nf = self.not_found_map.borrow_mut();
        let entry = nf.entry(key.to_string()).or_default();
        entry.props.extend(not_found.props);
        entry.raws.extend(not_found.raws);
        if not_found.obj.is_some() {
            entry.obj = not_found.obj;
        }
    }

    fn take_not_found_map(&self) -> NotFoundMap {
        self.not_found_map.take()
    }

    fn borrow_lang(&self) -> &HashMap<String, String> {
        &self.lang
    }
}

impl PeReplacer {
    pub fn new() -> Self {
        Self {
            lang: HashMap::new(),
            wire_map: WireMap::default(),
            not_found_map: RefCell::new(NotFoundMap::default()),
            template_parts: RefCell::new(HashMap::new()),
        }
    }

    pub fn with_lang(mut self, lang: HashMap<String, String>) -> Self {
        self.lang = lang;
        self
    }

    pub fn with_wire_map(mut self, wire_map: WireMap) -> Self {
        self.wire_map = wire_map;
        self
    }

    /// Replace a synthetic map lookup (`weapon_noise` / `weapon_trigger`).
    fn replace_synthetic(&self, obj: &mut Value, property: &str, synthetic: &str) {
        let Some(Value::String(s)) = path_mut(obj, property) else {
            return;
        };
        let raw = s.clone();
        if let Some(v) = self.get_key(synthetic, &raw) {
            *s = v.to_string();
        } else {
            let mut nfi = NotFoundItem::default();
            nfi.props.insert(raw.clone());
            nfi.raws.insert(raw.clone(), raw);
            self.record_not_found(synthetic, nfi);
        }
    }

    pub fn clear_not_found_map(&self) {
        self.not_found_map.borrow_mut().clear();
    }

    pub fn write_not_found_map<P: AsRef<Path>>(&self, path: P) -> Result<()> {
        let nf = self.not_found_map.borrow();
        std::fs::write(path, serde_json::to_string_pretty(&*nf)?)?;
        Ok(())
    }
}

impl Default for PeReplacer {
    fn default() -> Self {
        Self::new()
    }
}

fn record_missing(nfi: &mut Option<NotFoundItem>, prop: &str, raw: &str) {
    let n = nfi.get_or_insert_default();
    n.props.insert(prop.to_owned());
    n.raws.insert(prop.to_owned(), raw.to_owned());
}

fn process_level_stats(
    item: &mut Value,
    unique_name: &str,
    prop: &str,
    replacer: &impl Replacer,
    nfi: &mut Option<NotFoundItem>,
) -> Result<()> {
    let Some(level_stats) = item.get_mut(prop).and_then(Value::as_array_mut) else {
        return Ok(());
    };

    for (level_index, level) in level_stats.iter_mut().enumerate() {
        let Some(stats) = level
            .as_object_mut()
            .and_then(|level| level.get_mut("stats"))
            .and_then(Value::as_array_mut)
        else {
            continue;
        };
        for (stat_index, stat) in stats.iter_mut().enumerate() {
            let Some(raw) = stat.as_str().map(str::to_owned) else {
                continue;
            };
            let path = format!("{prop}.{level_index}.stats.{stat_index}");
            let Some(template_key) = replacer.get_template(unique_name, &path).cloned() else {
                record_missing(nfi, &path, &raw);
                continue;
            };
            match replacer.extract_vars(&template_key, &raw) {
                Ok(args) => {
                    *stat = json!({ "template": template_key, "args": args });
                }
                Err(_) => {
                    record_missing(nfi, &path, &raw);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use reqwest::Client;

    use crate::PubExportFetcher;
    use crate::neutral::PeReplacer;
    use crate::neutral::Replacer;
    use crate::wire::load_wire_map;

    #[test_log::test(tokio::test)]
    #[ignore = "reads the local cache/neutral fixture"]
    async fn it_works() -> eyre::Result<()> {
        let client = Client::new();
        let pef = PubExportFetcher::new(&client, "../cache/public-exports");
        let mut export = pef.load_from_cache()?;

        let lang = wf_cache::load_from_cache("../cache/temp/lang", wf_cache::GameLang::IntlZh)?;
        let lang = HashMap::from_iter(lang.into_iter());

        let replacer = PeReplacer::new()
            .with_wire_map(load_wire_map("../data/wire.json")?)
            .with_lang(lang);

        let (_, not_found) = super::export_to_neutral(&mut export, &replacer)?;
        std::fs::create_dir_all("../cache/neutral/temp/neutral")?;
        for (k, v) in export.iter() {
            std::fs::write(
                format!("../cache/neutral/temp/neutral/{}.json", k),
                serde_json::to_string_pretty(v)?,
            )?;
        }

        std::fs::write(
            "../cache/neutral/temp/not_found.json",
            serde_json::to_string_pretty(&not_found)?,
        )?;

        Ok(())
    }

    #[test]
    fn test_create_replacer() -> eyre::Result<()> {
        let wire: crate::WireMap = std::collections::HashMap::from([(
            "/Lotus/Upgrades/Test".to_owned(),
            std::collections::HashMap::from([(
                "name".to_owned(),
                "/Lotus/Language/Test/Name".to_owned(),
            )]),
        )]);
        let replacer = PeReplacer::new().with_wire_map(wire);
        assert_eq!(
            replacer.get_key("/Lotus/Upgrades/Test", "name").map(String::as_str),
            Some("/Lotus/Language/Test/Name")
        );
        Ok(())
    }
}
