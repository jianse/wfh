use std::collections::HashMap;

use super::NotFoundItem;
use crate::ReIndex;
use crate::Replacer;
use crate::Result;
use crate::json_ops::*;
use tracing::info;

pub(super) fn process_regions(
    json: &mut serde_json::Value,
    replacer: &impl Replacer,
    reverse_map: &mut HashMap<String, ReIndex>,
) -> Result<()> {
    let regions = get_array_mut(json, "ExportRegions")?;
    for (idx, item) in regions.iter_mut().enumerate() {
        let unique_name = get_str(item, "uniqueName")?.to_string();
        // add to reverse index map
        reverse_map.insert(
            unique_name.to_string(),
            ReIndex {
                category: "Regions".to_string(),
                prop: "ExportRegions".to_string(),
                index: idx,
            },
        );

        let mut nfi: Option<NotFoundItem> = None;

        // replace name with translations
        replacer.replace(item, &unique_name, "name", &mut nfi);

        let _system_index = get_u64(item, "systemIndex")?;
        // TODO: find system name from system index
        // set_property(item, "systemName", )?;

        if let Some(mut nfi) = nfi {
            nfi.obj = Some(item.clone());
            replacer.record_not_found(&unique_name, nfi);
        }
    }
    info!("{} regions processed", regions.len());
    Ok(())
}
