use std::collections::HashMap;

use crate::ReIndex;
use crate::Replacer;
use crate::Result;
use crate::json_ops::*;
use serde_json::json;
use tracing::info;

pub(super) fn process_warframes(
    json: &mut serde_json::Value,
    mf: &HashMap<String, String>,
    replacer: &impl Replacer,
    reverse_map: &mut HashMap<String, ReIndex>,
) -> Result<()> {
    // ExportAbilities
    let abilities = get_array_mut(json, "ExportAbilities")?;
    for (idx, item) in abilities.iter_mut().enumerate() {
        let unique_name = get_str(item, "abilityUniqueName")?.to_string();
        // add to reverse index map
        reverse_map.insert(
            unique_name.to_string(),
            ReIndex {
                category: "Warframes".to_string(),
                prop: "ExportAbilities".to_string(),
                index: idx,
            },
        );

        let mut nfi = None;

        // replace abilityName with translations
        replacer.replace(item, &unique_name, "abilityName", &mut nfi);

        // replace description with translations
        replacer.replace(item, &unique_name, "description", &mut nfi);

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
    info!("{} abilities processed", abilities.len());

    // ExportWarframes
    let warframes = get_array_mut(json, "ExportWarframes")?;
    for (idx, item) in warframes.iter_mut().enumerate() {
        let unique_name = get_str(item, "uniqueName")?.to_string();
        // add to reverse index map
        reverse_map.insert(
            unique_name.to_string(),
            ReIndex {
                category: "Warframes".to_string(),
                prop: "ExportWarframes".to_string(),
                index: idx,
            },
        );

        let mut nfi = None;

        // replace name with translations
        replacer.replace(item, &unique_name, "name", &mut nfi);

        // replace description with translations
        replacer.replace(item, &unique_name, "description", &mut nfi);

        // warframe abilities
        let abilities = get_array_mut(item, "abilities")?;
        for ability in abilities.iter_mut() {
            let a_unique_name = get_str(ability, "abilityUniqueName")?.to_string();

            let mut nfi = None;

            // replace abilityName with translations
            replacer.replace(ability, &a_unique_name, "abilityName", &mut nfi);

            // replace description with translations
            replacer.replace(ability, &a_unique_name, "description", &mut nfi);

            // textureLocation
            if let Some(texture_location) = mf.get(&a_unique_name) {
                set_value(ability, "textureLocation", json!(texture_location))?;
            } else {
                info!("{} not found in manifest", a_unique_name);
            }

            if let Some(mut nfi) = nfi {
                nfi.obj = Some(ability.clone());
                replacer.record_not_found(&a_unique_name, nfi);
            }
        }

        // passiveDescription
        replacer.replace(item, &unique_name, "passiveDescription", &mut nfi);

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
    info!("{} warframes processed", warframes.len());
    Ok(())
}
