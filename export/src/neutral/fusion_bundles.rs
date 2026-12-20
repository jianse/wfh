use std::collections::HashMap;

use super::NotFoundItem;
use crate::ReIndex;
use crate::Replacer;
use crate::Result;
use crate::json_ops::*;
use serde_json::json;
use tracing::info;

pub(super) fn process_fusion_bundles(
    json: &mut serde_json::Value,
    mf: &HashMap<String, String>,
    replacer: &impl Replacer,
    reverse_map: &mut HashMap<String, ReIndex>,
) -> Result<()> {
    let fusion_bundles = get_array_mut(json, "ExportFusionBundles")?;
    for (idx, item) in fusion_bundles.iter_mut().enumerate() {
        let unique_name = get_str(item, "uniqueName")?.to_string();
        // add to reverse index map
        reverse_map.insert(
            unique_name.to_string(),
            ReIndex {
                category: "FusionBundles".to_string(),
                prop: "ExportFusionBundles".to_string(),
                index: idx,
            },
        );

        // add name field
        // this is the only key we find in language files for fusion bundle
        set_value(item, "name", json!("/Lotus/Language/Items/FusionBundle"))?;

        let mut nfi: Option<NotFoundItem> = None;

        // replace name with translations
        // TODO: SOME OF THEM ARE DIFFERENT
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
    info!("{} fusion bundle processed", fusion_bundles.len());
    Ok(())
}
