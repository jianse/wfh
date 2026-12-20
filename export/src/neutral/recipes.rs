use std::collections::HashMap;

use crate::ReIndex;
use crate::Result;
use crate::json_ops::*;
use serde_json::json;
use tracing::debug;
use tracing::info;

pub(super) fn process_recipes(
    pe: &mut HashMap<String, serde_json::Value>,
    mf: &HashMap<String, String>,
    reverse_map: &mut HashMap<String, ReIndex>,
) -> Result<()> {
    let Some(mut json) = pe.remove("Recipes") else {
        return Ok(());
    };

    let recipes = get_array_mut(&mut json, "ExportRecipes")?;
    for (idx, item) in recipes.iter_mut().enumerate() {
        let unique_name = get_str(item, "uniqueName")?.to_string();
        // add to reverse index map
        reverse_map.insert(
            unique_name.to_string(),
            ReIndex {
                category: "Recipes".to_string(),
                prop: "ExportRecipes".to_string(),
                index: idx,
            },
        );

        // build name and description from its products
        let product_unique_name = get_str(item, "resultType")?;
        if let Some(idx) = reverse_map.get(product_unique_name) {
            set_value(item, "resultCategory", json!(idx.category))?;
            // unwrap on this is good
            let j = pe.get(&idx.category).unwrap();
            let arr = get_array(j, &idx.prop)?;
            let it = arr.get(idx.index).unwrap();
            // set_value(item, "resultItem", json!(it))?;

            let name = it.get("name");
            set_value(item, "name", json!(name))?;

            let description = it.get("description");
            set_value(item, "description", json!(description))?;
        } else {
            debug!("no reverse index for {}", product_unique_name)
        }

        // process ingredients
        let ingredients = get_array_mut(item, "ingredients")?;
        for ing in ingredients.iter_mut() {
            let item_type = get_str(ing, "ItemType")?.to_string();
            if let Some(idx) = reverse_map.get(&item_type) {
                set_value(ing, "category", json!(idx.category))?;

                // unwrap on this is good
                let j = pe.get(&idx.category).unwrap();
                let arr = get_array(j, &idx.prop)?;
                let it = arr.get(idx.index).unwrap();

                let name = it.get("name");
                set_value(ing, "ItemName", json!(name))?;

                let description = it.get("description");
                set_value(ing, "ItemDescription", json!(description))?;
            }
        }

        // add textureLocation field
        if let Some(texture_location) = mf.get(&unique_name) {
            set_value(item, "textureLocation", json!(texture_location))?;
        } else {
            info!("{} not found in manifest", unique_name);
        }
    }

    info!("{} recipes processed", recipes.len());
    pe.insert("Recipes".to_string(), json);
    Ok(())
}
