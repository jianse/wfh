//! Generate the `unique_name -> property path -> language key` wire map.
//!
//! A wire entry answers one question: which language key (a plain text key or an
//! interpolated template key) describes this property of this item?
//!
//! * a plain text property is matched by exact text equality against the values
//!   of the language table;
//! * an interpolated property (`levelStats.0.stats.0`, `stats`, ...) is matched
//!   by reproducing the observed text through a `|VAR|` template of the language
//!   table;
//! * a property that can not be decided automatically goes to the pending list
//!   (next to this file) so an administrator can resolve it. The existing wire
//!   file is the seed of a regeneration, so a manual decision survives.
//!
//! The file has one layout (version 3); a legacy bare map (version 1) or the
//! version 2 envelope are still readable:
//!
//! ```json
//! {
//!   "$meta":   { "version": 3, "lang": "intl_zh" },
//!   "$fields": { "<uniqueName>": { "<path>": "<language key>" } }
//! }
//! ```

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::path::Path;

use indexmap::IndexMap;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use crate::PublicExports;
use crate::error::Result;
use crate::template::PendingTemplate;
use crate::template::TemplateTable;
use crate::template::discover;
use crate::template::match_parts;
use crate::template::parse_template;

/// The old placeholder for "this property has no language key".
///
/// It is only recognised for reading old files; a generated map never writes
/// it. A property without a key is simply absent from `$fields` and listed as
/// pending.
const LEGACY_NO_KEY: &str = "[?]";

/// File name (next to `wire.json`) the pending entries are persisted to.
pub const PENDING_FILE: &str = "wire_pending.json";

/// Current layout version of `wire.json`.
pub const WIRE_VERSION: u32 = 3;

/// `uniqueName -> property path -> language key` (or template key).
pub type WireMap = HashMap<String, HashMap<String, String>>;

/// The whole content of `wire.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WireFile {
    /// `uniqueName -> property path -> language key`
    pub fields: WireMap,
    /// the language the wire map was cross-referenced against
    pub lang: String,
}

impl WireFile {
    /// The layout version of this content.
    pub fn version(&self) -> u32 {
        WIRE_VERSION
    }
}

/// A wire entry that could not be determined automatically.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingEntry {
    /// the item's unique name (or a synthetic key such as `weapon_noise` /
    /// `Intrinsics.0`)
    pub unique_name: String,
    /// the item property path (`name`, `description.0`, `levelStats.0.stats.0`)
    pub prop: String,
    /// the raw (unresolved) text
    pub raw: String,
    /// candidate language keys (empty when nothing matched at all)
    pub candidates: Vec<String>,
    /// why the entry is pending (`no_match`, `ambiguous`, `no_template_mapping`,
    /// `template_mismatch`, ...)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Result of a wire generation run.
#[derive(Debug, Default)]
pub struct WireGen {
    /// the generated wire map
    pub map: WireMap,
    /// entries that still need a manual decision
    pub pending: Vec<PendingEntry>,
}

/// `(path into the export, unique-name key, text props)`.
///
/// Paths use dots for array elements: `description.0`, `description.1`, ...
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
        &["name", "description", "compatName"],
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
        &["name", "description", "passiveDescription"],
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

/// Generate the wire map and the list of entries that need a manual decision.
///
/// This is the convenience wrapper used by tests; the service passes the other
/// language tables through [`generate_with`] so a template a client could not
/// resolve is not selected.
pub fn generate(
    pe: &PublicExports,
    lang_map: &IndexMap<String, String>,
    seed: &WireMap,
) -> WireGen {
    generate_with(pe, lang_map, "", &[], seed)
}

/// Generate the wire map against `lang_map` (identified as `lang_id`) and the
/// remaining language tables.
pub fn generate_with(
    pe: &PublicExports,
    lang_map: &IndexMap<String, String>,
    lang_id: &str,
    others: &[&IndexMap<String, String>],
    seed: &WireMap,
) -> WireGen {
    let reverse = reverse_text_index(lang_map);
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

    // Intrinsics have no uniqueName in the export; the transform addresses them
    // by their position (`Intrinsics.0`, `Intrinsics.0.ranks.1`).
    record_intrinsics(pe, &mut out, seed, &reverse, &mut pending);

    // Interpolated texts: the wire map stores the *template key* of each stat
    // slot. Discovery uses the same language table that will later extract the
    // arguments, so the value and the key stay in sync.
    record_interpolated_props(
        pe,
        lang_map,
        lang_id,
        others,
        &reverse,
        &mut out,
        seed,
        &mut pending,
    );

    // `noise` / `trigger` are not per-item language keys; they are a map from
    // the observed value to its key, addressed by the transform as a synthetic
    // `weapon_noise` / `weapon_trigger` item.
    record_weapon_attrs(pe, &mut out, seed, &reverse, &mut pending);

    // A legacy `[?]` written by an older generator is not a usable key, and the
    // old `description[0]` path spelling is superseded by `description.0`.
    for props in out.values_mut() {
        props.retain(|prop, key| key != LEGACY_NO_KEY && !prop.contains('['));
    }
    out.retain(|_, props| !props.is_empty());

    dedupe_pending(&mut pending);
    WireGen { map: out, pending }
}

fn reverse_text_index(lang_map: &IndexMap<String, String>) -> HashMap<&str, Vec<&str>> {
    let mut reverse: HashMap<&str, Vec<&str>> = HashMap::new();
    for (key, text) in lang_map {
        if !text.is_empty() {
            reverse.entry(text.as_str()).or_default().push(key.as_str());
        }
    }
    reverse
}

/// Regenerate the wire file next to `path` from `pe` + `lang_map`.
///
/// Both the field map and the pending list are seeded by what is already on
/// disk, so a manually curated row survives a regeneration.
pub fn refresh_wire_file_for<P: AsRef<Path>>(
    pe: &PublicExports,
    lang_map: &IndexMap<String, String>,
    lang_id: &str,
    others: &[&IndexMap<String, String>],
    path: P,
) -> Result<WireGen> {
    let path = path.as_ref();
    let previous = load_wire_file(path)?;

    let generated = generate_with(pe, lang_map, lang_id, others, &previous.fields);

    let wire = WireFile {
        fields: generated.map.clone(),
        lang: lang_id.to_owned(),
    };
    write_wire_file(path, &wire)?;
    write_pending_file(path.with_file_name(PENDING_FILE), &generated.pending)?;

    Ok(generated)
}

/// Write the pending list in a stable order, skipping an unchanged file.
pub fn write_pending_file<P: AsRef<Path>>(path: P, pending: &[PendingEntry]) -> Result<()> {
    let json = serde_json::to_string_pretty(pending)?;
    if std::fs::read(path.as_ref()).ok().as_deref() != Some(json.as_bytes()) {
        std::fs::write(path.as_ref(), json)?;
    }
    Ok(())
}

/// Read the pending list (an empty list when the file is absent).
pub fn load_pending_file<P: AsRef<Path>>(path: P) -> Result<Vec<PendingEntry>> {
    match std::fs::read(path) {
        Ok(buf) => Ok(serde_json::from_slice(&buf)?),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err.into()),
    }
}

/// Read a whole `wire.json`, accepting the grouped (version 2/3) layout and the
/// bare map of version 1.
pub fn load_wire_file<P: AsRef<Path>>(path: P) -> Result<WireFile> {
    let buf = match std::fs::read(path.as_ref()) {
        Ok(buf) => buf,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(WireFile::default()),
        Err(err) => return Err(err.into()),
    };
    let root: Value = serde_json::from_slice(&buf)?;
    let Some(obj) = root.as_object() else {
        return Ok(WireFile::default());
    };

    if obj.contains_key("$fields") || obj.contains_key("$meta") {
        let fields = obj
            .get("$fields")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default();
        let lang = obj
            .get("$meta")
            .and_then(|meta| meta.get("lang"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        return Ok(WireFile { fields, lang });
    }

    // version 1: the root *is* the field map
    Ok(WireFile {
        fields: serde_json::from_value(root)?,
        lang: String::new(),
    })
}

/// Load only the field map of a wire file.
pub fn load_wire_map<P: AsRef<Path>>(path: P) -> Result<WireMap> {
    Ok(load_wire_file(path)?.fields)
}

/// Serialize a whole wire file to `path` in a stable (sorted) order.
pub fn write_wire_file<P: AsRef<Path>>(path: P, wire: &WireFile) -> Result<()> {
    let sorted: HashMap<&str, HashMap<&str, &str>> = wire
        .fields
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

    let root = json!({
        "$meta": { "version": WIRE_VERSION, "lang": wire.lang },
        "$fields": sorted,
    });
    let json = serde_json::to_string_pretty(&root)?;
    if std::fs::read(path.as_ref()).ok().as_deref() != Some(json.as_bytes()) {
        std::fs::write(path.as_ref(), json)?;
    }
    Ok(())
}

/// Serialize a wire map to `path`, keeping the metadata of the file already
/// there.
pub fn write_wire_map<P: AsRef<Path>>(path: P, wire: &WireMap) -> Result<()> {
    let path = path.as_ref();
    let mut file = load_wire_file(path)?;
    file.fields = wire.clone();
    write_wire_file(path, &file)
}

fn array_at<'a>(pe: &'a PublicExports, path: &[&str]) -> Option<&'a Vec<Value>> {
    let mut cur = pe.get(*path.first()?)?;
    for part in &path[1..] {
        cur = cur.get(*part)?;
    }
    cur.as_array()
}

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
                        &format!("{prop}.{index}"),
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
            let old = seed_key(seed, unique, prop);
            if let Some(old) = old.filter(|old| keys.contains(&old.as_str())) {
                set_key(out, unique, prop, &old);
            } else {
                remove_key(out, unique, prop);
                pending.push(PendingEntry {
                    unique_name: unique.to_owned(),
                    prop: prop.to_owned(),
                    raw: raw.to_owned(),
                    candidates: keys.iter().map(|k| (*k).to_owned()).collect(),
                    reason: Some("ambiguous".to_owned()),
                });
            }
        }
        None => {
            // no text match: keep an already-resolved key, otherwise list it as
            // pending (and do not write a placeholder)
            if let Some(old) = seed_key(seed, unique, prop) {
                set_key(out, unique, prop, &old);
            } else {
                remove_key(out, unique, prop);
                pending.push(PendingEntry {
                    unique_name: unique.to_owned(),
                    prop: prop.to_owned(),
                    raw: raw.to_owned(),
                    candidates: Vec::new(),
                    reason: Some("no_match".to_owned()),
                });
            }
        }
    }
}

fn record_intrinsics(
    pe: &PublicExports,
    out: &mut WireMap,
    seed: &WireMap,
    reverse: &HashMap<&str, Vec<&str>>,
    pending: &mut Vec<PendingEntry>,
) {
    let Some(intrinsics) = array_at(pe, &["SortieRewards", "ExportIntrinsics"]) else {
        return;
    };
    for (index, intr) in intrinsics.iter().enumerate() {
        let unique = format!("Intrinsics.{index}");
        if let Some(raw) = intr.get("name").and_then(Value::as_str) {
            record_text(out, seed, reverse, &unique, "name", raw, pending);
        }
        if let Some(ranks) = intr.get("ranks").and_then(Value::as_array) {
            for (rank_index, rank) in ranks.iter().enumerate() {
                let unique = format!("Intrinsics.{index}.ranks.{rank_index}");
                for prop in ["name", "description"] {
                    if let Some(raw) = rank.get(prop).and_then(Value::as_str) {
                        record_text(out, seed, reverse, &unique, prop, raw, pending);
                    }
                }
            }
        }
    }
}

/// An interpolated property (`levelStats...`, ModSet `stats`) and its observed
/// text, collected before one template-discovery pass.
struct InterpolatedField {
    unique: String,
    prop: String,
    raw: String,
}

fn record_interpolated_props(
    pe: &PublicExports,
    lang_map: &IndexMap<String, String>,
    lang_id: &str,
    others: &[&IndexMap<String, String>],
    reverse: &HashMap<&str, Vec<&str>>,
    out: &mut WireMap,
    seed: &WireMap,
    pending: &mut Vec<PendingEntry>,
) {
    if lang_id.is_empty() {
        return;
    }

    let mut fields = Vec::new();
    for (cat, export) in [
        ("Upgrades", "ExportUpgrades"),
        ("Upgrades", "ExportAvionics"),
        ("Upgrades", "ExportFocusUpgrades"),
        ("RelicArcane", "ExportRelicArcane"),
    ] {
        let Some(items) = array_at(pe, &[cat, export]) else {
            continue;
        };
        for item in items {
            let Some(unique) = item.get("uniqueName").and_then(Value::as_str) else {
                continue;
            };
            collect_level_stats_fields(unique, item, &mut fields);
        }
    }

    // ModSet stats: one template describes every rank's line, so the path is
    // just `stats` (the transform reads the key once and extracts each level).
    if let Some(items) = array_at(pe, &["Upgrades", "ExportModSet"]) {
        for item in items {
            let Some(unique) = item.get("uniqueName").and_then(Value::as_str) else {
                continue;
            };
            if let Some(raw) = item
                .get("stats")
                .and_then(Value::as_array)
                .and_then(|stats| stats.first())
                .and_then(Value::as_str)
            {
                fields.push(InterpolatedField {
                    unique: unique.to_owned(),
                    prop: "stats".to_owned(),
                    raw: raw.to_owned(),
                });
            }
        }
    }

    if fields.is_empty() {
        return;
    }

    let texts: BTreeSet<&str> = fields.iter().map(|field| field.raw.as_str()).collect();
    let generated = discover(
        texts.iter().copied(),
        lang_map,
        lang_id,
        others,
        &TemplateTable::new(),
    );
    let pending_by_raw: HashMap<&str, &PendingTemplate> = generated
        .pending
        .iter()
        .map(|entry| (entry.raw.as_str(), entry))
        .collect();

    for field in fields {
        record_interpolated_field(
            out,
            seed,
            lang_map,
            &generated.table,
            &pending_by_raw,
            reverse,
            &field,
            pending,
        );
    }
}

fn collect_level_stats_fields(unique: &str, item: &Value, fields: &mut Vec<InterpolatedField>) {
    let Some(levels) = item.get("levelStats").and_then(Value::as_array) else {
        return;
    };
    for (level_index, level) in levels.iter().enumerate() {
        let Some(stats) = level.get("stats").and_then(Value::as_array) else {
            continue;
        };
        for (stat_index, stat) in stats.iter().enumerate() {
            let Some(raw) = stat.as_str() else {
                continue;
            };
            fields.push(InterpolatedField {
                unique: unique.to_owned(),
                prop: format!("levelStats.{level_index}.stats.{stat_index}"),
                raw: raw.to_owned(),
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn record_interpolated_field(
    out: &mut WireMap,
    seed: &WireMap,
    lang_map: &IndexMap<String, String>,
    templates: &crate::template::TemplateTable,
    pending_by_raw: &HashMap<&str, &PendingTemplate>,
    reverse: &HashMap<&str, Vec<&str>>,
    field: &InterpolatedField,
    pending: &mut Vec<PendingEntry>,
) {
    let raw = field.raw.as_str();
    if raw.is_empty() {
        return;
    }
    let unique = field.unique.as_str();
    let prop = field.prop.as_str();

    // An existing row is authoritative when it still reproduces the text.
    if let Some(old) = seed_key(seed, unique, prop)
        && template_matches(lang_map, &old, raw)
    {
        set_key(out, unique, prop, &old);
        return;
    }

    // A plain language key whose value is exactly this text is a valid template
    // too (it has no placeholders, so extraction yields empty args).
    if let Some(keys) = reverse.get(raw) {
        if keys.len() == 1 {
            set_key(out, unique, prop, keys[0]);
        } else {
            remove_key(out, unique, prop);
            pending.push(PendingEntry {
                unique_name: unique.to_owned(),
                prop: prop.to_owned(),
                raw: raw.to_owned(),
                candidates: keys.iter().map(|k| (*k).to_owned()).collect(),
                reason: Some("ambiguous".to_owned()),
            });
        }
        return;
    }

    if let Some(template) = templates.get(raw) {
        set_key(out, unique, prop, &template.key);
        return;
    }

    if let Some(entry) = pending_by_raw.get(raw) {
        let old = seed_key(seed, unique, prop);
        if let Some(old) = old.filter(|old| entry.candidates.contains(old)) {
            set_key(out, unique, prop, &old);
        } else {
            remove_key(out, unique, prop);
            pending.push(PendingEntry {
                unique_name: unique.to_owned(),
                prop: prop.to_owned(),
                raw: raw.to_owned(),
                candidates: entry.candidates.clone(),
                reason: Some(if entry.candidates.is_empty() {
                    "no_match".to_owned()
                } else {
                    "ambiguous".to_owned()
                }),
            });
        }
        return;
    }

    if let Some(old) = seed_key(seed, unique, prop) {
        set_key(out, unique, prop, &old);
    } else {
        remove_key(out, unique, prop);
        pending.push(PendingEntry {
            unique_name: unique.to_owned(),
            prop: prop.to_owned(),
            raw: raw.to_owned(),
            candidates: Vec::new(),
            reason: Some("no_template_mapping".to_owned()),
        });
    }
}

/// Whether `key`'s language text can reproduce `raw` (with or without
/// placeholders).
fn template_matches(lang_map: &IndexMap<String, String>, key: &str, raw: &str) -> bool {
    let Some(template) = lang_map.get(key) else {
        return false;
    };
    match parse_template(template) {
        Some(parts) => match_parts(&parts, raw).is_some(),
        None => template == raw,
    }
}

fn record_weapon_attrs(
    pe: &PublicExports,
    out: &mut WireMap,
    seed: &WireMap,
    reverse: &HashMap<&str, Vec<&str>>,
    pending: &mut Vec<PendingEntry>,
) {
    for (cat, export) in [("Weapons", "ExportWeapons"), ("Weapons", "ExportRailjackWeapons")] {
        let Some(items) = array_at(pe, &[cat, export]) else {
            continue;
        };
        for item in items {
            for (prop, synthetic) in [("noise", "weapon_noise"), ("trigger", "weapon_trigger")] {
                let Some(raw) = item.get(prop).and_then(Value::as_str) else {
                    continue;
                };
                if raw.is_empty() {
                    continue;
                }
                // The synthetic map is `synthetic -> raw value -> key`.
                match reverse.get(raw) {
                    Some(keys) if keys.len() == 1 => set_key(out, synthetic, raw, keys[0]),
                    Some(keys) => {
                        let old = seed_key(seed, synthetic, raw);
                        if let Some(old) = old.filter(|old| keys.contains(&old.as_str())) {
                            set_key(out, synthetic, raw, &old);
                        } else {
                            remove_key(out, synthetic, raw);
                            pending.push(PendingEntry {
                                unique_name: synthetic.to_owned(),
                                prop: raw.to_owned(),
                                raw: raw.to_owned(),
                                candidates: keys.iter().map(|k| (*k).to_owned()).collect(),
                                reason: Some("ambiguous".to_owned()),
                            });
                        }
                    }
                    None => {
                        if let Some(old) = seed_key(seed, synthetic, raw) {
                            set_key(out, synthetic, raw, &old);
                        } else {
                            remove_key(out, synthetic, raw);
                            pending.push(PendingEntry {
                                unique_name: synthetic.to_owned(),
                                prop: raw.to_owned(),
                                raw: raw.to_owned(),
                                candidates: Vec::new(),
                                reason: Some("no_match".to_owned()),
                            });
                        }
                    }
                }
            }
        }
    }
}

fn seed_key(seed: &WireMap, unique: &str, prop: &str) -> Option<String> {
    seed.get(unique)
        .and_then(|map| map.get(prop))
        .filter(|key| key.as_str() != LEGACY_NO_KEY)
        .cloned()
}

fn set_key(out: &mut WireMap, unique: &str, prop: &str, key: &str) {
    out.entry(unique.to_owned())
        .or_default()
        .insert(prop.to_owned(), key.to_owned());
}

fn remove_key(out: &mut WireMap, unique: &str, prop: &str) {
    if let Some(map) = out.get_mut(unique) {
        map.remove(prop);
        if map.is_empty() {
            out.remove(unique);
        }
    }
}

fn dedupe_pending(pending: &mut Vec<PendingEntry>) {
    let mut seen = std::collections::HashSet::new();
    pending.retain(|entry| seen.insert((entry.unique_name.clone(), entry.prop.clone())));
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
        // no candidate -> absent and listed as pending (never `[?]`)
        assert!(!wire.contains_key("/Lotus/Weapons/Bar"));
        assert_eq!(generated.pending.len(), 1);
        assert_eq!(generated.pending[0].unique_name, "/Lotus/Weapons/Bar");
        assert!(generated.pending[0].candidates.is_empty());
        assert_eq!(generated.pending[0].reason.as_deref(), Some("no_match"));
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
        assert_eq!(generated.pending[0].reason.as_deref(), Some("ambiguous"));
    }

    #[test]
    fn generates_template_fields_by_property_path() {
        let lang: IndexMap<String, String> = IndexMap::from([
            (
                "/Lotus/Language/Upgrades/WeaponDamage".to_owned(),
                "|val|% 伤害".to_owned(),
            ),
            (
                "/Lotus/Language/Items/FusionBundle".to_owned(),
                "融合核心".to_owned(),
            ),
        ]);
        let pe: PublicExports = HashMap::from([(
            "Upgrades".to_owned(),
            json!({ "ExportUpgrades": [{
                "uniqueName": "/Lotus/Upgrades/Mods/Rifle/Damage",
                "name": "未知",
                "levelStats": [
                    { "stats": ["+15% 伤害"] },
                    { "stats": ["+30% 伤害"] }
                ]
            }]}),
        )]);

        let generated = generate_with(&pe, &lang, "intl_zh", &[], &WireMap::new());
        let fields = generated.map.get("/Lotus/Upgrades/Mods/Rifle/Damage").unwrap();
        assert_eq!(
            fields["levelStats.0.stats.0"],
            "/Lotus/Language/Upgrades/WeaponDamage"
        );
        assert_eq!(
            fields["levelStats.1.stats.0"],
            "/Lotus/Language/Upgrades/WeaponDamage"
        );
    }

    #[test]
    fn hyphenated_paths_use_dots_for_arrays() {
        let lang: IndexMap<String, String> = IndexMap::from([(
            "/Lotus/Language/Items/Desc".to_owned(),
            "描述".to_owned(),
        )]);
        let pe: PublicExports = HashMap::from([(
            "Upgrades".to_owned(),
            json!({ "ExportUpgrades": [{
                "uniqueName": "/Lotus/Upgrades/Mods/Rifle/Desc",
                "description": ["描述"]
            }]}),
        )]);
        let generated = generate(&pe, &lang, &WireMap::new());
        assert_eq!(
            generated.map["/Lotus/Upgrades/Mods/Rifle/Desc"]["description.0"],
            "/Lotus/Language/Items/Desc"
        );
    }

    /// The file keeps the field map and the metadata, and both the grouped
    /// layout and the legacy bare map are readable.
    #[test]
    fn wire_file_round_trips_both_layouts() {
        let dir = std::env::temp_dir().join(format!("wf-wire-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wire.json");

        let wire = WireFile {
            fields: WireMap::from([(
                "/Lotus/Weapons/Braton".to_owned(),
                HashMap::from([(
                    "name".to_owned(),
                    "/Lotus/Language/Weapons/BratonName".to_owned(),
                )]),
            )]),
            lang: "intl_zh".to_owned(),
        };
        write_wire_file(&path, &wire).unwrap();

        let loaded = load_wire_file(&path).unwrap();
        assert_eq!(loaded.fields, wire.fields);
        assert_eq!(loaded.lang, "intl_zh");

        // the legacy layout (the bare map) is still accepted
        let legacy = dir.join("legacy.json");
        std::fs::write(
            &legacy,
            serde_json::to_vec(&json!({
                "/Lotus/Weapons/Braton": { "name": "/Lotus/Language/Weapons/BratonName" }
            }))
            .unwrap(),
        )
        .unwrap();
        let loaded = load_wire_file(&legacy).unwrap();
        assert_eq!(loaded.fields, wire.fields);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
