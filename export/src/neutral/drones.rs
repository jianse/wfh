use std::collections::HashMap;

use tracing::info;

use crate::ReIndex;
use crate::neutral::Replacer;

use super::NotFoundItem;
use crate::Result;
use crate::json_ops::*;
use serde_json::json;

pub(super) fn process_drones(
    json: &mut serde_json::Value,
    mf: &HashMap<String, String>,
    replacer: &impl Replacer,
    reverse_map: &mut HashMap<String, ReIndex>,
) -> Result<()> {
    let drones = get_array_mut(json, "ExportDrones")?;
    for (idx, item) in drones.iter_mut().enumerate() {
        let unique_name = get_str(item, "uniqueName")?.to_string();
        // add to reverse index map
        reverse_map.insert(
            unique_name.to_string(),
            ReIndex {
                category: "Drones".to_string(),
                prop: "ExportDrones".to_string(),
                index: idx,
            },
        );

        let mut nfi: Option<NotFoundItem> = None;

        // replace name with translations
        replacer.replace(item, &unique_name, "name", &mut nfi);

        // description
        replacer.replace(item, &unique_name, "description", &mut nfi);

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
    info!("{} drones processed", drones.len());
    Ok(())
}
