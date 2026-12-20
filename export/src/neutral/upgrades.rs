use std::collections::HashMap;

use super::NotFoundItem;
use super::process_level_stats;
use crate::ReIndex;
use crate::Replacer;
use crate::Result;
use crate::json_ops::*;
use serde_json::json;
use tracing::info;

pub(super) fn process_upgrades(
    json: &mut serde_json::Value,
    mf: &HashMap<String, String>,
    replacer: &impl Replacer,
    reverse_map: &mut HashMap<String, ReIndex>,
) -> Result<()> {
    // railjack mods
    let avionics = get_array_mut(json, "ExportAvionics")?;
    for (idx, item) in avionics.iter_mut().enumerate() {
        let unique_name = get_str(item, "uniqueName")?.to_string();

        // add to reverse index map
        reverse_map.insert(
            unique_name.to_string(),
            ReIndex {
                category: "Upgrades".to_string(),
                prop: "ExportAvionics".to_string(),
                index: idx,
            },
        );

        let mut nfi: Option<NotFoundItem> = None;

        // replace name with translations
        replacer.replace(item, &unique_name, "name", &mut nfi);

        //  levelStats
        process_level_stats(item, &unique_name, "levelStats", replacer, &mut nfi)?;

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
    info!("{} avionics processed", avionics.len());

    let focus = get_array_mut(json, "ExportFocusUpgrades")?;
    for (idx, item) in focus.iter_mut().enumerate() {
        let unique_name = get_str(item, "uniqueName")?.to_string();
        // add to reverse index map
        reverse_map.insert(
            unique_name.to_string(),
            ReIndex {
                category: "Upgrades".to_string(),
                prop: "ExportFocusUpgrades".to_string(),
                index: idx,
            },
        );

        let mut nfi: Option<NotFoundItem> = None;
        // name
        replacer.replace(item, &unique_name, "name", &mut nfi);

        //  levelStats
        process_level_stats(item, &unique_name, "levelStats", replacer, &mut nfi)?;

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

    let mod_set = get_array_mut(json, "ExportModSet")?;
    for (idx, item) in mod_set.iter_mut().enumerate() {
        let unique_name = get_str(item, "uniqueName")?.to_string();
        // add to reverse index map
        reverse_map.insert(
            unique_name.to_string(),
            ReIndex {
                category: "Upgrades".to_string(),
                prop: "ExportModSet".to_string(),
                index: idx,
            },
        );

        let mut nfi: Option<NotFoundItem> = None;
        if let serde_json::Value::Array(arr) = &mut item["stats"] {
            if let Some(template_key) = replacer.get_template(&unique_name, "stats").cloned() {
                for (si, i) in arr.iter_mut().enumerate() {
                    if let Some(stat) = i.as_str() {
                        let raw = stat.to_owned();
                        match replacer.extract_vars(&template_key, &raw) {
                            Ok(vars) => {
                                *i = json!({ "template": template_key, "args": vars });
                            }
                            Err(_) => {
                                let n = nfi.get_or_insert_default();
                                let prop = format!("stats.{si}");
                                n.props.insert(prop.clone());
                                n.raws.insert(prop, raw);
                            }
                        }
                    }
                }
            } else {
                let n = nfi.get_or_insert_default();
                n.props.insert("stats".to_owned());
                if let Some(raw) = arr.first().and_then(|v| v.as_str()) {
                    n.raws.insert("stats".to_owned(), raw.to_owned());
                }
            }
        }

        if let Some(mut nfi) = nfi {
            nfi.obj = Some(item.clone());
            replacer.record_not_found(&unique_name, nfi);
        }
    }

    let upgrades = get_array_mut(json, "ExportUpgrades")?;
    for (idx, item) in upgrades.iter_mut().enumerate() {
        let unique_name = get_str(item, "uniqueName")?.to_string();
        // add to reverse index map
        reverse_map.insert(
            unique_name.to_string(),
            ReIndex {
                category: "Upgrades".to_string(),
                prop: "ExportUpgrades".to_string(),
                index: idx,
            },
        );

        let mut nfi: Option<NotFoundItem> = None;

        // replace name with translations
        replacer.replace(item, &unique_name, "name", &mut nfi);

        // description
        for di in 0..item["description"]
            .as_array()
            .map(|e| e.len())
            .unwrap_or_default()
        {
            replacer.replace(item, &unique_name, &format!("description.{}", di), &mut nfi);
        }

        // compatName
        replacer.replace(item, &unique_name, "compatName", &mut nfi);

        //  levelStats
        process_level_stats(item, &unique_name, "levelStats", replacer, &mut nfi)?;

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
    info!("{} upgrades processed", upgrades.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use regex::Regex;

    use crate::neutral::parse_template;

    // #[test]
    // fn test_process_upgrades() -> eyre::Result<()> {

    // }

    #[test]
    fn test_template_to_regex() -> eyre::Result<()> {
        let template =
            "每击落一个敌方单位，最大护盾增加 |VAL|%，持续 |DURATION| 秒（最多叠加 |STACKS| 次）";
        let re = Regex::new(r"\|(\w+)\|").unwrap();
        let mut t = template.to_string();

        let mut names = vec![];
        for m in re.captures_iter(template) {
            let (n, [v]) = m.extract();
            // m.
            println!("{} {}", n, v);
            t = t.replace(n, &format!(r"(?<{}>[\w\.]+)", v));
            // println!("{}: {}", n, v)
            names.push(v);
        }
        println!("\"{}\"", t);
        let value = "每击落一个敌方单位，最大护盾增加 1.5%，持续 10 秒（最多叠加 10 次）";

        let re1 = Regex::new(&t).unwrap();

        let cap = re1.captures(value).unwrap();

        for name in names {
            println!("{} {}", name, cap.name(name).unwrap().as_str());
        }

        Ok(())
    }

    #[test]
    fn test_parse_template() -> eyre::Result<()> {
        let template =
            "每击落一个敌方单位，最大护盾增加 |VAL|%，持续 |DURATION| 秒（最多叠加 |STACKS| 次）";
        let r = parse_template(template).expect("the template has placeholders");
        println!("{:?}", r);
        Ok(())
    }

    #[test]
    #[ignore = "reads the local cache/neutral fixture"]
    fn test_upgrade_stats() -> eyre::Result<()> {
        let s = std::fs::read_to_string("../cache/neutral/temp/origin/Upgrades.json")?;
        let json: serde_json::Value = serde_json::from_str(&s)?;

        let avionics = &json["ExportAvionics"];
        for a in avionics.as_array().unwrap() {
            let unique_name = a["name"].as_str().unwrap();
            // println!("{}", unique_name);
            let mut lens = HashSet::new();
            if let Some(sts) = a["levelStats"].as_array() {
                for st in sts {
                    let l = st["stats"].as_array().unwrap().len();
                    lens.insert(l);
                }
                if lens.len() > 1 {
                    println!("{} {}", unique_name, lens.len());
                }
            }
        }

        Ok(())
    }
}
