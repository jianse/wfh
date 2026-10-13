use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use indexmap::IndexMap;
use serde_json::Map;
use serde_json::Value;

use crate::PublicExports;
use crate::error::Result;

/// `unique_name -> prop -> language key` map (`data/wire.json`).
pub type WireMap = HashMap<String, HashMap<String, String>>;

/// The unique-name property names used by the public export items.
const UNIQUE_NAME_KEYS: [&str; 2] = ["uniqueName", "abilityUniqueName"];

/// Text properties that are always considered for replacement, even when they
/// are missing from the wire map (so `NoMapping` can be reported).
const TEXT_PROPS: [&str; 3] = ["name", "description", "abilityName"];

/// Placeholder meaning "this prop has no language key".
const NO_KEY: &str = "[?]";

/// Why a text value could not be replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplaceFailureReason {
    /// no entry for `(unique_name, prop)` in the wire map
    NoMapping,
    /// the wire map maps the prop to the `[?]` placeholder
    NoKey,
    /// a language key exists but the language table has no text for it
    NoTranslation,
}

/// A text value that could not be replaced.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReplaceFailure {
    pub unique_name: String,
    pub prop: String,
    pub reason: ReplaceFailureReason,
    /// the value that could not be replaced
    pub value: String,
}

impl ReplaceFailure {
    /// Location of the failure, e.g. `/Lotus/Weapons/Braton@name`.
    pub fn location(&self) -> String {
        format!("{}@{}", self.unique_name, self.prop)
    }
}

/// Result of a replacement run.
#[derive(Debug, Default, Clone)]
pub struct ReplaceReport {
    /// number of values that were replaced (with text or an internal key)
    pub replaced: usize,
    /// values that could not be replaced
    pub failures: Vec<ReplaceFailure>,
}

/// Load a `data/wire.json` map.
pub fn load_wire_map<P: AsRef<Path>>(path: P) -> Result<WireMap> {
    let buf = std::fs::read(path)?;
    Ok(serde_json::from_slice(&buf)?)
}

/// Result of looking up `(unique_name, prop)` in the wire map.
enum WireLookup<'a> {
    Key(&'a str),
    Placeholder,
    Missing,
}

/// Holds the wire map and the language map and performs text replacement,
/// recording the lookups that failed.
pub struct LangHolder<'a> {
    lang_map: &'a IndexMap<String, String>,
    map_record: WireMap,
    failures: RefCell<Vec<ReplaceFailure>>,
}

impl<'a> LangHolder<'a> {
    pub fn new<P: AsRef<Path>>(
        record_path: P,
        lang_map: &'a IndexMap<String, String>,
    ) -> Result<Self> {
        Ok(Self::from_wire_map(load_wire_map(record_path)?, lang_map))
    }

    /// Build from an already parsed wire map.
    pub fn from_wire_map(map_record: WireMap, lang_map: &'a IndexMap<String, String>) -> Self {
        Self {
            lang_map,
            map_record,
            failures: RefCell::new(Vec::new()),
        }
    }

    fn lookup(&self, unique_name: &str, prop: &str) -> WireLookup<'_> {
        match self
            .map_record
            .get(unique_name)
            .and_then(|map| map.get(prop))
        {
            None => WireLookup::Missing,
            Some(key) if key == NO_KEY => WireLookup::Placeholder,
            Some(key) => WireLookup::Key(key),
        }
    }

    fn text(&self, key: &str) -> Option<&String> {
        self.lang_map.get(key)
    }

    /// Replace a single text slot.
    ///
    /// - translated text available -> the text
    /// - key without text -> the internal language key (recorded as
    ///   [`ReplaceFailureReason::NoTranslation`])
    /// - `[?]` -> left untouched, recorded as [`ReplaceFailureReason::NoKey`]
    /// - no mapping and a non-internationalized value -> recorded as
    ///   [`ReplaceFailureReason::NoMapping`]
    ///
    /// Returns whether the slot was replaced.
    pub fn replace_text_slot(&self, slot: &mut Value, unique_name: &str, prop: &str) -> bool {
        let Some(value) = slot.as_str().map(str::to_owned) else {
            return false;
        };
        if value.is_empty() {
            return false;
        }

        match self.lookup(unique_name, prop) {
            WireLookup::Key(key) => {
                if let Some(text) = self.text(key) {
                    *slot = Value::String(text.clone());
                } else {
                    // fall back to the internal key so clients can still resolve it
                    *slot = Value::String(key.to_owned());
                    self.record(
                        ReplaceFailureReason::NoTranslation,
                        unique_name,
                        prop,
                        value,
                    );
                }
                true
            }
            WireLookup::Placeholder => {
                self.record(ReplaceFailureReason::NoKey, unique_name, prop, value);
                false
            }
            WireLookup::Missing => {
                if !is_internationalized(&value) {
                    self.record(ReplaceFailureReason::NoMapping, unique_name, prop, value);
                }
                false
            }
        }
    }

    /// Replace an object property, if present.
    pub fn replace_text(&self, json: &mut Value, unique_name: &str, prop: &str) -> bool {
        match json.get_mut(prop) {
            Some(slot) => self.replace_text_slot(slot, unique_name, prop),
            None => false,
        }
    }

    /// Drain the recorded failures.
    pub fn take_failures(&self) -> Vec<ReplaceFailure> {
        self.failures.borrow_mut().drain(..).collect()
    }

    /// Read a raw language text by its key.
    pub fn get_raw(&self, text_key: &str) -> Option<&String> {
        self.lang_map.get(text_key)
    }

    fn record(&self, reason: ReplaceFailureReason, unique_name: &str, prop: &str, value: String) {
        self.failures.borrow_mut().push(ReplaceFailure {
            unique_name: unique_name.to_owned(),
            prop: prop.to_owned(),
            reason,
            value,
        });
    }
}

/// Replace every text value described by the wire map in `value`, recording the
/// replacements that failed.
///
/// Safe to run on an already processed export: values that are already
/// internationalized (a language key or translated text) are left untouched.
pub fn replace_with_internal_keys(value: &mut Value, holder: &LangHolder) -> ReplaceReport {
    let mut replaced = 0;
    walk(value, holder, &mut replaced);
    ReplaceReport {
        replaced,
        failures: holder.take_failures(),
    }
}

/// Apply [`replace_with_internal_keys`] to every category of a public export.
pub fn replace_all(pe: &mut PublicExports, holder: &LangHolder) -> ReplaceReport {
    let mut report = ReplaceReport::default();
    for value in pe.values_mut() {
        let r = replace_with_internal_keys(value, holder);
        report.replaced += r.replaced;
        report.failures.extend(r.failures);
    }
    report
}

fn walk(value: &mut Value, holder: &LangHolder, replaced: &mut usize) {
    match value {
        Value::Array(items) => {
            for item in items {
                walk(item, holder, replaced);
            }
        }
        Value::Object(obj) => {
            if let Some(unique_name) = object_unique_name(obj).map(str::to_owned) {
                let mut props: Vec<String> = TEXT_PROPS.iter().map(|p| p.to_string()).collect();
                if let Some(map) = holder.map_record.get(&unique_name) {
                    for key in map.keys() {
                        if !props.contains(key) {
                            props.push(key.clone());
                        }
                    }
                }

                for prop in props {
                    let did_replace = if let Some((base, index)) = parse_indexed_prop(&prop) {
                        match obj
                            .get_mut(base)
                            .and_then(Value::as_array_mut)
                            .and_then(|arr| arr.get_mut(index))
                        {
                            Some(slot) => holder.replace_text_slot(slot, &unique_name, &prop),
                            None => false,
                        }
                    } else {
                        match obj.get_mut(&prop) {
                            Some(slot) => holder.replace_text_slot(slot, &unique_name, &prop),
                            None => false,
                        }
                    };
                    if did_replace {
                        *replaced += 1;
                    }
                }
            }
            for child in obj.values_mut() {
                walk(child, holder, replaced);
            }
        }
        _ => {}
    }
}

fn object_unique_name(obj: &Map<String, Value>) -> Option<&str> {
    UNIQUE_NAME_KEYS
        .iter()
        .find_map(|key| obj.get(*key).and_then(Value::as_str))
}

/// Parse a `name[index]` prop into `("name", index)`.
fn parse_indexed_prop(prop: &str) -> Option<(&str, usize)> {
    let open = prop.find('[')?;
    let close = prop.rfind(']')?;
    if close != prop.len() - 1 || close <= open + 1 {
        return None;
    }
    let index = prop[open + 1..close].parse().ok()?;
    Some((&prop[..open], index))
}

/// Whether a text value is already internationalized: an internal language key
/// or a translated string (contains non-ASCII characters).
fn is_internationalized(value: &str) -> bool {
    value.starts_with("/Lotus/Language") || !value.is_ascii()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn holder<'a>(lang_map: &'a IndexMap<String, String>) -> LangHolder<'a> {
        let wire: WireMap = HashMap::from([(
            "/Lotus/Weapons/Braton".to_owned(),
            HashMap::from([
                (
                    "name".to_owned(),
                    "/Lotus/Language/Weapons/BratonName".to_owned(),
                ),
                ("description".to_owned(), NO_KEY.to_owned()),
            ]),
        )]);
        LangHolder::from_wire_map(wire, lang_map)
    }

    #[test]
    fn replaces_with_text_or_key_and_records_failures() {
        let lang_map: IndexMap<String, String> = IndexMap::from([(
            "/Lotus/Language/Weapons/BratonName".to_owned(),
            "布拉丁".to_owned(),
        )]);
        let h = holder(&lang_map);

        let mut value = json!({
            "ExportWeapons": [
                { "uniqueName": "/Lotus/Weapons/Braton", "name": "Braton", "description": "old" },
                { "uniqueName": "/Lotus/Weapons/Foo", "name": "Foo" },
                { "uniqueName": "/Lotus/Weapons/Bar", "name": "巴" },
            ]
        });

        let report = replace_with_internal_keys(&mut value, &h);

        // name -> translated text, description -> left as-is
        assert_eq!(report.replaced, 1);
        assert_eq!(value["ExportWeapons"][0]["name"], "布拉丁");
        assert_eq!(value["ExportWeapons"][0]["description"], "old");

        // failures: NoKey for description, NoMapping for the un-mapped item
        let reasons: Vec<_> = report.failures.iter().map(|f| f.reason).collect();
        assert!(reasons.contains(&ReplaceFailureReason::NoKey));
        assert!(reasons.contains(&ReplaceFailureReason::NoMapping));

        let no_key = report
            .failures
            .iter()
            .find(|f| f.reason == ReplaceFailureReason::NoKey)
            .unwrap();
        assert_eq!(no_key.location(), "/Lotus/Weapons/Braton@description");

        // already translated value is not reported
        assert!(
            !report
                .failures
                .iter()
                .any(|f| f.unique_name == "/Lotus/Weapons/Bar")
        );
    }

    #[test]
    fn falls_back_to_internal_key_without_translation() {
        let lang_map: IndexMap<String, String> = IndexMap::new();
        let h = holder(&lang_map);

        let mut value = json!({ "uniqueName": "/Lotus/Weapons/Braton", "name": "Braton" });
        let report = replace_with_internal_keys(&mut value, &h);

        assert_eq!(report.replaced, 1);
        assert_eq!(value["name"], "/Lotus/Language/Weapons/BratonName");
        assert_eq!(report.failures.len(), 1);
        assert_eq!(
            report.failures[0].reason,
            ReplaceFailureReason::NoTranslation
        );
    }
}
