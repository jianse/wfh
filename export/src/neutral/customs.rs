use std::collections::HashMap;
use tracing::info;

use crate::NotFoundItem;
use crate::ReIndex;
use crate::Result;
use crate::json_ops::*;

use super::Replacer;
use serde_json::json;

pub(super) fn process_customs(
    json: &mut serde_json::Value,
    mf: &HashMap<String, String>,
    replacer: &impl Replacer,
    reverse_map: &mut HashMap<String, ReIndex>,
) -> Result<()> {
    let customs = get_array_mut(json, "ExportCustoms")?;
    for (idx, item) in customs.iter_mut().enumerate() {
        let unique_name = get_str(item, "uniqueName")?.to_string();
        // add to reverse index map
        reverse_map.insert(
            unique_name.to_string(),
            ReIndex {
                category: "Customs".to_string(),
                prop: "ExportCustoms".to_string(),
                index: idx,
            },
        );

        let mut nfi: Option<NotFoundItem> = None;

        replacer.replace(item, &unique_name, "name", &mut nfi);

        // replace description with translations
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
    info!("{} customs processed", customs.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn test_json() {
        let mut json = json!({
            "a": "b",
            "c": [1,2,3],
            "d": {
                "e": "f"
            }
        });

        let v = &mut json["c"][0];
        dbg!(v);
    }
}
