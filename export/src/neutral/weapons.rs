use std::collections::HashMap;

use crate::ReIndex;
use crate::Replacer;
use crate::Result;
use crate::json_ops::*;
use serde_json::Value;
use serde_json::json;
use tracing::info;

pub(super) fn process_weapons(
    json: &mut Value,
    mf: &HashMap<String, String>,
    replacer: &impl Replacer,
    reverse_map: &mut HashMap<String, ReIndex>,
) -> Result<()> {
    let railjack_weapons = get_array_mut(json, "ExportRailjackWeapons")?;
    for (idx, item) in railjack_weapons.iter_mut().enumerate() {
        let unique_name = get_str(item, "uniqueName")?.to_string();
        // add to reverse index map
        reverse_map.insert(
            unique_name.to_string(),
            ReIndex {
                category: "Weapons".to_string(),
                prop: "ExportRailjackWeapons".to_string(),
                index: idx,
            },
        );
        let mut nfi = None;

        // replace name with translations
        replacer.replace(item, &unique_name, "name", &mut nfi);

        // replace description with translations
        replacer.replace(item, &unique_name, "description", &mut nfi);

        replacer.replace_weapon_noise(item, "noise");

        replacer.replace_weapon_trigger(item, "trigger");

        // textureLocation
        if let Some(texture_location) = mf.get(&unique_name) {
            set_value(item, "textureLocation", json!(texture_location))?;
        } else {
            info!("{} not found in manifest", unique_name);
        }

        if let Some(mut nfi) = nfi {
            nfi.obj = Some(item.clone());
            replacer.record_not_found(&unique_name, nfi);
        }
    }
    info!("{} railjack weapons processed", railjack_weapons.len());

    let weapons = get_array_mut(json, "ExportWeapons")?;
    for (idx, item) in weapons.iter_mut().enumerate() {
        let unique_name = get_str(item, "uniqueName")?.to_string();
        // add to reverse index map
        reverse_map.insert(
            unique_name.to_string(),
            ReIndex {
                category: "Weapons".to_string(),
                prop: "ExportWeapons".to_string(),
                index: idx,
            },
        );

        let mut nfi = None;

        // replace name with translations
        replacer.replace(item, &unique_name, "name", &mut nfi);

        // replace description with translations
        replacer.replace(item, &unique_name, "description", &mut nfi);

        replacer.replace_weapon_noise(item, "noise");

        replacer.replace_weapon_trigger(item, "trigger");

        // add textureLocation field
        if let Some(texture_location) = mf.get(&unique_name) {
            set_value(item, "textureLocation", json!(texture_location))?;
        } else {
            info!("{} not found in manifest", unique_name);
        }

        if let Some(mut nfi) = nfi {
            nfi.obj = Some(item.clone());
            replacer.record_not_found(&unique_name, nfi);
        }
    }
    info!("{} weapons processed", weapons.len());
    Ok(())
}
