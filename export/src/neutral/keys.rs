use std::collections::HashMap;

use super::NotFoundItem;
use crate::ReIndex;
use crate::Replacer;
use crate::Result;
use crate::json_ops::*;
use serde_json::json;
use tracing::info;

pub(super) fn process_keys(
    json: &mut serde_json::Value,
    mf: &HashMap<String, String>,
    replacer: &impl Replacer,
    reverse_map: &mut HashMap<String, ReIndex>,
) -> Result<()> {
    let keys = get_array_mut(json, "ExportKeys")?;
    for (idx, item) in keys.iter_mut().enumerate() {
        let unique_name = get_str(item, "uniqueName")?.to_string();
        // add to reverse index map
        reverse_map.insert(
            unique_name.to_string(),
            ReIndex {
                category: "Keys".to_string(),
                prop: "ExportKeys".to_string(),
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
    info!("{} keys processed", keys.len());
    Ok(())
}
