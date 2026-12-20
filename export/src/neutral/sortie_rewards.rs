use std::collections::HashMap;

use crate::ReIndex;
use crate::Replacer;
use crate::Result;
use crate::json_ops::*;
use serde_json::json;
use tracing::info;

pub(super) fn process_sortie_rewards(
    json: &mut serde_json::Value,
    mf: &HashMap<String, String>,
    replacer: &impl Replacer,
    reverse_map: &mut HashMap<String, ReIndex>,
) -> Result<()> {
    let intrinsics = get_mut(json, "ExportIntrinsics")?;

    if let Some(intrinsics) = intrinsics.as_array_mut() {
        for (inter_index, intr) in intrinsics.iter_mut().enumerate() {
            let unique_name = format!("Intrinsics.{inter_index}");

            let mut nfi = None;

            replacer.replace(intr, &unique_name, "name", &mut nfi);

            if let Some(mut nfi) = nfi {
                nfi.obj = Some(intr.clone());
                replacer.record_not_found(&unique_name, nfi);
            }

            if let Some(ranks) = intr.get_mut("ranks")
                && let Some(ranks) = ranks.as_array_mut()
            {
                for (rank_index, rank) in ranks.iter_mut().enumerate() {
                    let unique_name = format!("Intrinsics.{inter_index}.ranks.{rank_index}");

                    let mut nfi = None;

                    replacer.replace(rank, &unique_name, "name", &mut nfi);
                    replacer.replace(rank, &unique_name, "description", &mut nfi);

                    if let Some(mut nfi) = nfi {
                        nfi.obj = Some(rank.clone());
                        replacer.record_not_found(&unique_name, nfi);
                    }
                }
            }
        }
    }

    let nightwave = get_mut(json, "ExportNightwave")?;

    // let challenges = get_array_mut(nightwave, "challenges")?;
    if let Some(challenges) = nightwave.get_mut("challenges")
        && let Some(challenges) = challenges.as_array_mut()
    {
        for item in challenges.iter_mut() {
            let unique_name = get_str(item, "uniqueName")?.to_string();
            // // add to reverse index map
            // reverse_map.insert(
            //     unique_name.to_string(),
            //     ReIndex {
            //         category: "SortieRewards".to_string(),
            //         prop: "ExportNightwave.challenges".to_string(),
            //         index: idx,
            //     },
            // );

            let mut nfi = None;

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
        info!("{} nightwave challenges processed", challenges.len());
    }

    // nightwave rewards
    // if let Some(rewards) = nightwave.get_mut("rewards")
    //     && let Some(rewards) = rewards.as_array_mut()
    // {
    //     for (idx, item) in rewards.iter_mut().enumerate() {
    //         let unique_name = get_str(item, "uniqueName")?.to_string();
    //         // add to reverse index map
    //         reverse_map.insert(
    //             unique_name.to_string(),
    //             ReIndex {
    //                 category: "SortieRewards".to_string(),
    //                 prop: "ExportNightwave.rewards".to_string(),
    //                 index: idx,
    //             },
    //         );
    //     }
    // }

    // other
    let other = &mut json["ExportOther"];
    if let Some(other) = other.as_array_mut() {
        for (idx, item) in other.iter_mut().enumerate() {
            let unique_name = get_str(item, "uniqueName")?.to_string();
            // add to reverse index map
            reverse_map.insert(
                unique_name.to_string(),
                ReIndex {
                    category: "SortieRewards".to_string(),
                    prop: "ExportOther".to_string(),
                    index: idx,
                },
            );

            let mut nfi = None;
            replacer.replace(item, &unique_name, "name", &mut nfi);
            replacer.replace(item, &unique_name, "description", &mut nfi);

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
    }

    Ok(())
}
