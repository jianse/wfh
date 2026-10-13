//! Generate the `unique_name -> prop -> language key` wire map.
//!
//! This ports the reference `gen_index.py` / `gen_wire.py` process: for every
//! translatable text value in a *raw* public export, find the language keys
//! whose text is identical to it.
//!
//! - exactly one key matches -> that key becomes the mapping
//! - no key matches -> the `[?]` placeholder
//! - several keys match -> keep the key already resolved in the seed map when it
//!   is still a candidate, otherwise drop the prop
//!
//! Entries that could not be decided automatically are returned as
//! [`PendingEntry`]s (and persisted next to the wire file) so an administrator
//! can resolve them manually. The seed is the previously generated
//! `data/wire.json`, so historical entries and manually resolved ambiguities
//! survive a regeneration.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::Path;

use indexmap::IndexMap;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::PublicExports;
use crate::error::Result;
use crate::lang::WireMap;

/// Placeholder meaning "this prop has no language key".
const NO_KEY: &str = "[?]";

/// File name (next to `wire.json`) the pending entries are persisted to.
pub const PENDING_FILE: &str = "wire_pending.json";

/// A wire entry that could not be determined automatically.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingEntry {
    /// the item's unique name
    pub unique_name: String,
    /// the item property (`name`, `description[0]`, ...)
    pub prop: String,
    /// the raw (unresolved) text
    pub raw: String,
    /// candidate language keys (empty when nothing matched at all)
    pub candidates: Vec<String>,
}

/// Result of a wire generation run.
#[derive(Debug, Default)]
pub struct WireGen {
    /// the generated wire map
    pub map: WireMap,
    /// entries that still need a manual decision
    pub pending: Vec<PendingEntry>,
}

/// `(path into the export, unique-name key, text props)` for every category
/// processed by the reference implementation.
const SPECS: &[(&[&str], &str, &[&str])] = &[
    (
        &["Customs", "ExportCustoms"],
        "uniqueName",
        &["name", "description"],
    ),
    (
        &["Drones", "ExportDrones"],
        "uniqueName",
        &["name", "description"],
    ),
    (
        &["Flavour", "ExportFlavour"],
        "uniqueName",
        &["name", "description"],
    ),
    (
        &["Gear", "ExportGear"],
        "uniqueName",
        &["name", "description"],
    ),
    (
        &["Keys", "ExportKeys"],
        "uniqueName",
        &["name", "description"],
    ),
    (&["Regions", "ExportRegions"], "uniqueName", &["name"]),
    (
        &["RelicArcane", "ExportRelicArcane"],
        "uniqueName",
        &["name", "description"],
    ),
    (
        &["Resources", "ExportResources"],
        "uniqueName",
        &["name", "description"],
    ),
    (
        &["Sentinels", "ExportSentinels"],
        "uniqueName",
        &["name", "description"],
    ),
    (
        &["SortieRewards", "ExportNightwave", "challenges"],
        "uniqueName",
        &["name", "description"],
    ),
    (
        &["SortieRewards", "ExportRailjack", "nodes"],
        "uniqueName",
        &["name"],
    ),
    (
        &["SortieRewards", "ExportOther"],
        "uniqueName",
        &["name", "description"],
    ),
    (
        &["Upgrades", "ExportUpgrades"],
        "uniqueName",
        &["name", "description"],
    ),
    (
        &["Upgrades", "ExportAvionics"],
        "uniqueName",
        &["name", "description"],
    ),
    (
        &["Upgrades", "ExportFocusUpgrades"],
        "uniqueName",
        &["name"],
    ),
    (
        &["Warframes", "ExportWarframes"],
        "uniqueName",
        &["name", "description"],
    ),
    (
        &["Warframes", "ExportAbilities"],
        "abilityUniqueName",
        &["abilityName", "description"],
    ),
    (
        &["Weapons", "ExportWeapons"],
        "uniqueName",
        &["name", "description"],
    ),
    (
        &["Weapons", "ExportRailjackWeapons"],
        "uniqueName",
        &["name", "description"],
    ),
];

/// Generate the wire map only (see [`generate`]).
pub fn generate_wire_map(
    pe: &PublicExports,
    lang_map: &IndexMap<String, String>,
    seed: &WireMap,
) -> WireMap {
    generate(pe, lang_map, seed).map
}

/// Generate the wire map and the list of entries that need a manual decision.
pub fn generate(
    pe: &PublicExports,
    lang_map: &IndexMap<String, String>,
    seed: &WireMap,
) -> WireGen {
    // text -> all language keys carrying that text
    let mut reverse: HashMap<&str, Vec<&str>> = HashMap::new();
    for (key, text) in lang_map {
        if !text.is_empty() {
            reverse.entry(text.as_str()).or_default().push(key.as_str());
        }
    }

    let mut out = seed.clone();
    let mut pending = Vec::new();

    for (path, unique_key, props) in SPECS {
        let Some(items) = array_at(pe, path) else {
            continue;
        };
        for item in items {
            let Some(unique) = item.get(*unique_key).and_then(Value::as_str) else {
                continue;
            };
            for prop in *props {
                record_prop(&mut out, seed, &reverse, unique, prop, item, &mut pending);
            }
        }
    }

    // warframe abilities live inline under each warframe
    if let Some(items) = array_at(pe, &["Warframes", "ExportWarframes"]) {
        for item in items {
            let Some(Value::Array(abilities)) = item.get("abilities") else {
                continue;
            };
            for ability in abilities {
                let Some(unique) = ability.get("abilityUniqueName").and_then(Value::as_str) else {
                    continue;
                };
                for prop in ["abilityName", "description"] {
                    record_prop(
                        &mut out,
                        seed,
                        &reverse,
                        unique,
                        prop,
                        ability,
                        &mut pending,
                    );
                }
            }
        }
    }

    WireGen { map: out, pending }
}

/// Regenerate the wire map at `path` from `pe` + `lang_map`, seeded by the
/// existing file, and persist it together with the pending entries.
pub fn refresh_wire_file<P: AsRef<Path>>(
    pe: &PublicExports,
    lang_map: &IndexMap<String, String>,
    path: P,
) -> Result<WireGen> {
    let path = path.as_ref();
    let seed: WireMap = std::fs::read(path)
        .ok()
        .and_then(|buf| serde_json::from_slice(&buf).ok())
        .unwrap_or_default();

    let generated = generate(pe, lang_map, &seed);
    write_wire_map(path, &generated.map)?;

    let pending_path = path.with_file_name(PENDING_FILE);
    let json = serde_json::to_string_pretty(&generated.pending)?;
    if std::fs::read(&pending_path).ok().as_deref() != Some(json.as_bytes()) {
        std::fs::write(&pending_path, json)?;
    }

    Ok(generated)
}

/// Serialize a wire map to `path` in a stable (sorted) order.
pub fn write_wire_map<P: AsRef<Path>>(path: P, wire: &WireMap) -> Result<()> {
    let sorted: BTreeMap<&str, BTreeMap<&str, &str>> = wire
        .iter()
        .map(|(name, props)| {
            (
                name.as_str(),
                props
                    .iter()
                    .map(|(p, k)| (p.as_str(), k.as_str()))
                    .collect(),
            )
        })
        .collect();

    let json = serde_json::to_string_pretty(&sorted)?;
    if std::fs::read(path.as_ref()).ok().as_deref() != Some(json.as_bytes()) {
        std::fs::write(path.as_ref(), json)?;
    }
    Ok(())
}

fn array_at<'a>(pe: &'a PublicExports, path: &[&str]) -> Option<&'a Vec<Value>> {
    let mut cur = pe.get(*path.first()?)?;
    for part in &path[1..] {
        cur = cur.get(*part)?;
    }
    cur.as_array()
}

#[allow(clippy::too_many_arguments)]
fn record_prop(
    out: &mut WireMap,
    seed: &WireMap,
    reverse: &HashMap<&str, Vec<&str>>,
    unique: &str,
    prop: &str,
    item: &Value,
    pending: &mut Vec<PendingEntry>,
) {
    match item.get(prop) {
        Some(Value::String(raw)) => {
            record_text(out, seed, reverse, unique, prop, raw, pending);
        }
        Some(Value::Array(list)) => {
            for (index, value) in list.iter().enumerate() {
                if let Value::String(raw) = value {
                    record_text(
                        out,
                        seed,
                        reverse,
                        unique,
                        &format!("{prop}[{index}]"),
                        raw,
                        pending,
                    );
                }
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn record_text(
    out: &mut WireMap,
    seed: &WireMap,
    reverse: &HashMap<&str, Vec<&str>>,
    unique: &str,
    prop: &str,
    raw: &str,
    pending: &mut Vec<PendingEntry>,
) {
    if raw.is_empty() {
        return;
    }

    match reverse.get(raw) {
        Some(keys) if keys.len() == 1 => {
            set_key(out, unique, prop, keys[0]);
        }
        Some(keys) => {
            // ambiguous: keep the previously resolved key only when it is still
            // one of the candidates, otherwise list it for a manual decision
            let resolved = seed
                .get(unique)
                .and_then(|map| map.get(prop))
                .is_some_and(|old| old != NO_KEY && keys.contains(&old.as_str()));
            if !resolved {
                if let Some(map) = out.get_mut(unique) {
                    map.remove(prop);
                }
                pending.push(PendingEntry {
                    unique_name: unique.to_owned(),
                    prop: prop.to_owned(),
                    raw: raw.to_owned(),
                    candidates: keys.iter().map(|k| (*k).to_owned()).collect(),
                });
            }
        }
        None => {
            // no text match: keep an already-resolved key, otherwise mark it as
            // having no language key and list it for a manual decision
            let known = seed
                .get(unique)
                .and_then(|map| map.get(prop))
                .is_some_and(|key| key != NO_KEY);
            if !known {
                set_key(out, unique, prop, NO_KEY);
                pending.push(PendingEntry {
                    unique_name: unique.to_owned(),
                    prop: prop.to_owned(),
                    raw: raw.to_owned(),
                    candidates: Vec::new(),
                });
            }
        }
    }
}

fn set_key(out: &mut WireMap, unique: &str, prop: &str, key: &str) {
    out.entry(unique.to_owned())
        .or_default()
        .insert(prop.to_owned(), key.to_owned());
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn generates_unique_unknown_and_seeded_multiple() {
        let lang: IndexMap<String, String> = IndexMap::from([
            (
                "/Lotus/Language/Weapons/BratonName".to_owned(),
                "布拉丁".to_owned(),
            ),
            (
                "/Lotus/Language/Weapons/FooName".to_owned(),
                "布拉丁".to_owned(),
            ),
        ]);

        let pe: PublicExports = HashMap::from([(
            "Weapons".to_owned(),
            json!({ "ExportWeapons": [
                { "uniqueName": "/Lotus/Weapons/Braton", "name": "布拉丁" },
                { "uniqueName": "/Lotus/Weapons/Bar", "name": "未知文本" }
            ]}),
        )]);

        let seed: WireMap = HashMap::from([(
            "/Lotus/Weapons/Braton".to_owned(),
            HashMap::from([(
                "name".to_owned(),
                "/Lotus/Language/Weapons/BratonName".to_owned(),
            )]),
        )]);

        let generated = generate(&pe, &lang, &seed);
        let wire = &generated.map;

        // multiple candidates, but the seed key is a valid candidate -> kept
        assert_eq!(
            wire["/Lotus/Weapons/Braton"]["name"],
            "/Lotus/Language/Weapons/BratonName"
        );
        // no candidate -> placeholder, and listed as pending
        assert_eq!(wire["/Lotus/Weapons/Bar"]["name"], NO_KEY);
        assert_eq!(generated.pending.len(), 1);
        assert_eq!(generated.pending[0].unique_name, "/Lotus/Weapons/Bar");
        assert!(generated.pending[0].candidates.is_empty());
    }

    #[test]
    fn lists_ambiguous_entries_as_pending() {
        let lang: IndexMap<String, String> = IndexMap::from([
            ("/Lotus/Language/A".to_owned(), "重复".to_owned()),
            ("/Lotus/Language/B".to_owned(), "重复".to_owned()),
        ]);
        let pe: PublicExports = HashMap::from([(
            "Weapons".to_owned(),
            json!({ "ExportWeapons": [
                { "uniqueName": "/Lotus/Weapons/Braton", "name": "重复" }
            ]}),
        )]);

        let generated = generate(&pe, &lang, &WireMap::new());
        assert!(generated.map.get("/Lotus/Weapons/Braton").is_none());
        assert_eq!(generated.pending.len(), 1);
        assert_eq!(generated.pending[0].candidates.len(), 2);
    }
}
