use std::collections::HashMap;

use crate::ReIndex;
use crate::Replacer;
use crate::Result;
use crate::error::ExportError;
use crate::json_ops::*;
use crate::neutral::process_level_stats;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use tracing::debug;
use tracing::info;
use tracing::warn;

/// find item in pe by unique name
fn find_item<'a>(
    reverse_map: &HashMap<String, ReIndex>,
    pe: &'a HashMap<String, serde_json::Value>,
    unique_name: &str,
) -> Result<Option<&'a Value>> {
    let idx = reverse_map.get(unique_name).or_else(|| {
        let unique_name = unique_name.replace("/Lotus/StoreItems", "/Lotus");
        reverse_map.get(&unique_name)
    });

    if let Some(idx) = idx
        && let Some(cat) = pe.get(&idx.category)
    {
        let i = get_path(cat, &idx.prop)?;
        let r = i.as_array().and_then(|a| a.get(idx.index));
        return Ok(r);
    }
    Ok(None)
}

#[derive(Serialize, Default)]
struct RelicArcane<'a> {
    #[serde(rename = "ExportRelics")]
    relics: Vec<&'a Value>,
    #[serde(rename = "ExportArcane")]
    arcane: Vec<&'a Value>,
}

struct RelicMeta<'a> {
    cats_map: HashMap<&'a String, &'a String>,
    era_map: HashMap<&'a String, &'a String>,
}

impl<'a> RelicMeta<'a> {
    pub fn to_era(&self, s: &str) -> Option<&&String> {
        self.era_map.get(&s.to_owned())
    }

    pub fn to_category(&self, s: &str) -> Option<&&String> {
        self.cats_map.get(&s.to_owned())
    }
}

fn build_index<'a>(replacer: &'a impl Replacer) -> RelicMeta<'a> {
    let lang = replacer.borrow_lang();
    let cats_map = lang
        .iter()
        .filter(|e| e.0.starts_with("/Lotus/Language/Relics/Category_"))
        .map(|e| (e.1, e.0))
        .collect::<HashMap<&String, &String>>();
    let era_map = lang
        .iter()
        .filter(|e| e.0.starts_with("/Lotus/Language/Relics/Era_"))
        .map(|e| (e.1, e.0))
        .collect::<HashMap<&String, &String>>();
    RelicMeta { cats_map, era_map }
}

pub(super) fn process_relic_arcane(
    pe: &mut HashMap<String, serde_json::Value>,
    mf: &HashMap<String, String>,
    replacer: &impl Replacer,
    reverse_map: &mut HashMap<String, ReIndex>,
) -> Result<()> {
    let mut obj = pe
        .remove("RelicArcane")
        .ok_or_else(|| ExportError::NoSuchExport("RelicArcane".to_owned()))?;

    let relic_arcane = get_array_mut(&mut obj, "ExportRelicArcane")?;

    let mut res = RelicArcane::default();

    let meta = build_index(replacer);

    for item in relic_arcane.iter_mut() {
        let unique_name = get_str(item, "uniqueName")?.to_string();

        // add to reverse index map
        // reverse_map.insert(
        //     unique_name.to_string(),
        //     ReIndex {
        //         category: "RelicArcane".to_string(),
        //         prop: "ExportRelicArcane".to_string(),
        //         index: idx,
        //     },
        // );

        // add textureLocation field
        if let Some(texture_location) = mf.get(&unique_name) {
            set_value(item, "textureLocation", json!(texture_location))?;
        } else {
            info!("{} not found in manifest", unique_name);
        }

        if unique_name.starts_with("/Lotus/Types/Game/Projections") {
            // this is relic

            reverse_map.insert(
                unique_name.to_string(),
                ReIndex {
                    category: "RelicArcane".to_string(),
                    prop: "ExportRelics".to_string(),
                    index: res.relics.len(),
                },
            );

            let name = get_str(item, "name")?.to_string();
            item.as_object_mut().unwrap().remove("name");
            // all relic names are templated with `/Lotus/Language/Relics/VoidProjectionName`

            let mut parts = name.split(" ");
            let era = parts.next().unwrap_or("");
            let era = meta.to_era(era);
            set_value(item, "era", json!(era))?;

            let category = parts.next().unwrap_or("");
            let category = meta.to_category(category);
            set_value(item, "category", json!(category))?;

            let mut nfi = None;

            // description
            replacer.replace(item, &unique_name, "description", &mut nfi);

            // relic rewards
            let rewards = get_array_mut(item, "relicRewards")?;
            for item in rewards.iter_mut() {
                let reward_name = get_str(item, "rewardName")?.to_string();

                // find from reverse index
                if let Some(i) = find_item(reverse_map, pe, &reward_name)? {
                    let name = i.get("name");
                    if let Some(name) = name {
                        set_value(item, "name", json!(name))?;
                    } else {
                        debug!("no name for {reward_name}");
                    }
                }
            }

            res.relics.push(item);

            if let Some(mut nfi) = nfi {
                nfi.obj = Some(item.clone());
                replacer.record_not_found(&unique_name, nfi);
            }
        } else if unique_name.starts_with("/Lotus/Upgrades/CosmeticEnhancers") {
            // this is arcane
            reverse_map.insert(
                unique_name.to_string(),
                ReIndex {
                    category: "RelicArcane".to_string(),
                    prop: "ExportArcane".to_string(),
                    index: res.arcane.len(),
                },
            );

            // replace name with translations
            let mut nfi = None;
            replacer.replace(item, &unique_name, "name", &mut nfi);

            process_level_stats(item, &unique_name, "levelStats", replacer, &mut nfi)?;

            res.arcane.push(item);

            if let Some(mut nfi) = nfi {
                nfi.obj = Some(item.clone());
                replacer.record_not_found(&unique_name, nfi);
            }
        } else {
            warn!("unknown relic arcane type: {unique_name}")
        }
    }
    pe.insert("RelicArcane".to_string(), json!(res));
    info!("{} relic arcane processed", relic_arcane.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use serde_json::Value;

    #[test]
    #[ignore = "reads the local cache/neutral fixture"]
    fn verify_arcane_level_stats() -> eyre::Result<()> {
        let s = std::fs::read_to_string("../cache/neutral/temp/origin/RelicArcane.json")?;
        let obj = serde_json::from_str::<Value>(&s)?;
        let mut descs = HashSet::new();
        for item in obj["ExportRelicArcane"].as_array().unwrap() {
            if item["uniqueName"]
                .as_str()
                .unwrap()
                .starts_with("/Lotus/Types/Game/Projections")
            {
                descs.insert(item["description"].as_str().unwrap());
            }
        }

        dbg!(descs);

        Ok(())
    }
}
