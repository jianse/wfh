use std::collections::HashMap;
use std::fmt::Debug;
use std::fmt::Display;
use std::fs::File;
use std::fs::{self};
use std::io::BufReader;
use std::ops::Deref;
use std::path::Path;
use std::path::PathBuf;
use std::time::Instant;

use bon::bon;
use chrono::DateTime;
use chrono::Days;
use chrono::Duration;
use chrono::TimeZone;
use chrono::Utc;
use export::PE;
use export::PublicExports;
use export::ReverseMap;
use export::get_opt_array;
use export::get_opt_u64;
use export::get_str;
use export::get_u64;
use http::StatusCode;
use http::header::ETAG;
use http::header::IF_NONE_MATCH;
use indexmap::IndexMap;
use reqwest::Client;
use reqwest::IntoUrl;
use search::LangIndex;
use serde::Deserialize;
use serde::Serialize;
use serde_with::TryFromInto;
use serde_with::serde_as;
use tokio::sync::Mutex;
use tokio::sync::RwLock;
use tokio::sync::RwLockReadGuard;
use tracing::info;
use tracing::warn;
use wf_cache::GameLang;

use crate::api::BizError;
use crate::api::BizResult;
use crate::api::raw_world_state::CalendarEvent;
use crate::api::raw_world_state::TRisk;
use crate::api::raw_world_state::TVariable;
use crate::api::raw_world_state::model::RawWorldState;

// global deps
// pub(super) static G_DEPS: LazyLock<RwLock<Deps>> = LazyLock::new(|| RwLock::new(Deps::default()));

// // 全局准入锁：只用于同步 load_deps 的执行
// static LOAD_DEPS_MUTEX: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

fn translate_reward(reward: &mut super::model::Reward, deps: &Deps) -> BizResult<()> {
    if let Some(items) = reward.items.as_mut() {
        let names = items.iter().map(|i| deps.find_game_item(i)).collect();
        reward.item_names = Some(names);
    }

    if let Some(counted_items) = reward.counted_items.as_mut() {
        for item in counted_items.iter_mut() {
            let (name, count) = deps.find_game_item_counted(&item.item_type);
            item.item_name = Some(name);
            item.item_count_sum = Some(count * item.item_count);
        }
    }
    Ok(())
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SentientOutpost {
    pub activation: DateTime<Utc>,

    pub expiry: DateTime<Utc>,

    pub node: String,

    pub node_name: Option<String>,

    pub mission_type: Option<String>,
}

impl SentientOutpost {
    fn new(node_code: u64, time: DateTime<Utc>, deps: &Deps) -> Self {
        let offset = time.timestamp() % 1800;
        let activation = time - Duration::seconds(offset);
        let expiry = activation + Duration::minutes(30);
        let node = format!("CrewBattleNode{node_code}");
        // let  mut
        if let Some(region) = deps.get_region(&node) {
            Self {
                activation,
                expiry,
                node,
                node_name: Some(region.name.to_owned()),
                mission_type: Some(deps.get_mission_type_by_tag(&region.mission_type)),
            }
        } else {
            Self {
                activation,
                expiry,
                node,
                node_name: None,
                mission_type: None,
            }
        }
        // todo!("123456")
    }
}

/// add fields to raw world state.
/// mostly for display
pub async fn fill_raw_world_state(raw: &mut RawWorldState, deps: &Deps) -> BizResult<()> {
    let instant = Instant::now();

    // let deps = G_DEPS.read().await;

    // goals
    for goal in raw.goals.iter_mut() {
        // goal's desc actually is goal's name
        goal.desc = goal.desc.to_owned();

        // goal's node
        if let Some(node) = goal.node.as_mut()
            && let Some(region) = deps.get_region(node)
        {
            *node = region.with_plant();
        };

        // only exist in "GhoulEmergence"
        if let Some(victim_node) = goal.victim_node.as_mut()
            && let Some(region) = deps.get_region(victim_node)
        {
            *victim_node = region.with_plant();
        };

        // goal's tooltip actually is goal's desc
        if let Some(tooltip) = goal.tooltip.as_mut() {
            *tooltip = tooltip.to_owned();
        }

        if let Some(reward) = goal.reward.as_mut() {
            translate_reward(reward, deps)?;
        }

        if let Some(irs) = goal.interim_rewards.as_mut() {
            for reward in irs.iter_mut() {
                translate_reward(reward, deps)?;
            }
        }
    }

    // alerts
    for alert in raw.alerts.iter_mut() {
        // alert.mission_info.location
        if let Some(region) = deps.get_region(&alert.mission_info.location) {
            alert.mission_info.location = region.with_plant();
        };

        // alert.mission_info.mission_type
        alert.mission_info.mission_type =
            deps.get_mission_type_by_tag(&alert.mission_info.mission_type);

        if let Some(desc_text) = alert.mission_info.desc_text.as_mut() {
            *desc_text = desc_text.to_owned();
        }
        // translate alert.mission_info.rewards
        translate_reward(&mut alert.mission_info.mission_reward, deps)?;
    }

    // ActiveMissions
    for mission in raw.active_missions.iter_mut() {
        // mission.node
        if let Some(region) = deps.get_region(&mission.node) {
            mission.node = region.with_plant();
        };

        // mission.mission_type
        mission.mission_type = deps.get_mission_type_by_tag(&mission.mission_type);
    }

    // void storm
    for void_storm in raw.void_storms.iter_mut() {
        // void_storm.node
        if let Some(region) = deps.get_region(&void_storm.node) {
            void_storm.node = region.with_plant();
            void_storm.mission_type = Some(deps.get_mission_type_by_tag(&region.mission_type));
        };
    }

    // add steel path weekly rewards
    raw.steel_path = Some(from_time(raw.time, deps));

    // fill daily deals
    for daily_deal in raw.daily_deals.iter_mut() {
        daily_deal.store_item_name = Some(deps.find_game_item(&daily_deal.store_item));
    }

    // lite sortie
    for lite_sortie in raw.lite_sorties.iter_mut() {
        lite_sortie.boss_name = Some(deps.get_sortie_boss_name(&lite_sortie.boss));
        for mission in lite_sortie.missions.iter_mut() {
            // mission.node
            if let Some(region) = deps.get_region(&mission.node) {
                mission.node = region.with_plant();
            };
            mission.mission_type = deps.get_mission_type_by_tag(&mission.mission_type);
        }
        // lite sortie rewards are bound to boss
        // add them in front end should be good
    }

    // add sentient outpost info
    let tmp: serde_json::Value = serde_json::from_str(&raw.tmp)?;
    if let Some(node_num) = get_opt_u64(&tmp, "sfn")? {
        raw.sentient_outpost = Some(SentientOutpost::new(node_num, raw.time, deps));
    }

    // sorties
    for sortie in raw.sorties.iter_mut() {
        for variant in sortie.variants.iter_mut() {
            if let Some(region) = deps.get_region(&variant.node) {
                variant.node = region.with_plant();
            };
            variant.mission_type = deps.get_mission_type_by_tag(&variant.mission_type);

            // 修正器保留语言键，模板参数随负载一起给前端插值
            if let Some(modifier) = deps.get_sortie_modifier(&variant.modifier_type) {
                let vars = (!modifier.vars.is_empty()).then(|| modifier.vars.clone());
                variant.modifier_name = Some(modifier.name.clone());
                variant.modifier_name_vars = vars.clone();
                variant.modifier_description = Some(modifier.description.clone());
                variant.modifier_description_vars = vars;
            } else {
                warn!("unknown modifier type: {}", variant.modifier_type);
                variant.modifier_name = Some(variant.modifier_type.clone())
            }
        }
    }

    // void traders
    for trader in raw.void_traders.iter_mut() {
        // trader.node
        if let Some(region) = deps.get_region(&trader.node) {
            trader.node = region.with_plant();
        };

        // translate manifest
        if let Some(manifest) = trader.manifest.as_mut() {
            for item in manifest.iter_mut() {
                item.item_name = Some(deps.find_game_item(&item.item_type));
            }
        }
    }

    // prime traders
    for trader in raw.prime_vault_traders.iter_mut() {
        // trader.node
        if let Some(region) = deps.get_region(&trader.node) {
            trader.node = region.with_plant();
        };

        for item in trader.manifest.iter_mut() {
            item.item_name = Some(deps.find_game_item(&item.item_type));
        }

        for item in trader.evergreen_manifest.iter_mut() {
            item.item_name = Some(deps.find_game_item(&item.item_type));
        }
    }

    // night wave：名称与描述都是语言键，`|COUNT|` 交给前端按当前语言插值
    for challenge in raw.season_info.active_challenges.iter_mut() {
        if let Some(c) = deps.get_nightwave_challenge(&challenge.challenge) {
            challenge.name = Some(c.name.clone());
            challenge.description = Some(c.description.clone());
            challenge.desc_vars = Some(HashMap::from([(
                "COUNT".to_owned(),
                c.required.to_string(),
            )]));
            challenge.xp = Some(c.standing);
        }
    }

    // invasions
    for invasion in raw.invasions.iter_mut() {
        // invasion.node
        if let Some(region) = deps.get_region(&invasion.node) {
            invasion.node = region.with_plant();
        };

        if let Some(reward) = invasion.attacker_reward.as_mut() {
            translate_reward(reward, deps)?;
        }

        translate_reward(&mut invasion.defender_reward, deps)?;

        invasion.attacker_mission_info.faction =
            deps.get_faction(&invasion.attacker_mission_info.faction);
        invasion.defender_mission_info.faction =
            deps.get_faction(&invasion.defender_mission_info.faction);

        // TODO: translate modifiers
    }

    // endless xp schedule
    for sche in raw.endless_xp_schedule.iter_mut() {
        for exc in sche.category_choices.iter_mut() {
            match exc.category.as_str() {
                "EXC_NORMAL" => {
                    let mut t_choices = vec![];
                    for c in exc.choices.iter_mut() {
                        t_choices.push(
                            deps.the_circuit
                                .warframes
                                .get(c)
                                .cloned()
                                .unwrap_or(c.clone()),
                        );
                        *c = deps.the_circuit.get_warframe_name(c, deps)
                    }
                    exc.choices_ex = Some(t_choices);
                }
                "EXC_HARD" => {
                    let mut t_choices = vec![];
                    for c in exc.choices.iter_mut() {
                        t_choices.push(
                            deps.the_circuit
                                .incarnons
                                .get(c)
                                .cloned()
                                .unwrap_or(c.clone()),
                        );
                        *c = deps.the_circuit.get_incarnon_name(c, deps)
                    }
                    exc.choices_ex = Some(t_choices);
                }

                _ => {
                    warn!("unknown endless xp category: {}", exc.category);
                }
            }
        }
    }

    // conquests
    for conquest in raw.conquests.iter_mut() {
        // 个人参数
        let mut t_variables = vec![];
        for var in conquest.variables.iter_mut() {
            let r = if let Some(pair) = deps.conquests.variables.get(var) {
                TVariable {
                    name: pair.name.to_owned(),
                    desc: pair.description.to_owned(),
                }
            } else {
                warn!("unknown conquest risk: {}", var);
                TVariable {
                    name: var.clone(),
                    desc: var.clone(),
                }
            };
            t_variables.push(r);
        }
        conquest.t_variables = Some(t_variables);

        // missions
        for m in conquest.missions.iter_mut() {
            m.mission_type = deps.get_mission_type_by_tag(&m.mission_type);
            m.faction = deps.get_faction(&m.faction);
            for d in m.difficulties.iter_mut() {
                // 偏差
                match conquest.r#type.as_str() {
                    "CT_LAB" => {
                        if let Some(pair) = deps.conquests.deviations.lab.get(&d.deviation) {
                            // *var = pair.clone();
                            d.deviation = pair.name.to_owned();
                            d.deviation_desc = Some(pair.description.to_owned());
                        } else {
                            warn!("unknown conquest deviation: {}", d.deviation);
                        }
                    }
                    "CT_HEX" => {
                        if let Some(pair) = deps.conquests.deviations.hex.get(&d.deviation) {
                            // *var = pair.clone();
                            d.deviation = pair.name.to_owned();
                            d.deviation_desc = Some(pair.description.to_owned());
                        } else {
                            warn!("unknown conquest deviation: {}", d.deviation);
                        }
                    }
                    _ => {
                        warn!("unknown conquest type: {}", conquest.r#type);
                    }
                };

                let mut t_risks = vec![];
                // 风险变量
                for risk in d.risks.iter_mut() {
                    let r = if let Some(pair) = deps.conquests.risks.get(risk) {
                        TRisk {
                            name: pair.name.to_owned(),
                            desc: pair.description.to_owned(),
                        }
                    } else {
                        warn!("unknown conquest risk: {}", risk);
                        TRisk {
                            name: risk.clone(),
                            desc: risk.clone(),
                        }
                    };
                    t_risks.push(r);
                }
                d.t_risks = Some(t_risks);
            }
        }
    }

    // TODO: 1999 calendar missions
    for season in raw.known_calendar_seasons.iter_mut() {
        for day in season.days.iter_mut() {
            // empty events possibly means birthday event
            // add birthday event info via day.day property
            if day.events.is_empty() {
                // todo!("birthday event")
                if let Some(name) = deps.hex_calender.birthday.get(&day.day) {
                    day.events.push(CalendarEvent::Birthday {
                        title: HexCalendar::BIRTHDAY_TITLE.to_owned(),
                        desc: HexCalendar::BIRTHDAY_DESC.to_owned(),
                        desc_vars: Some(HashMap::from([(
                            HexCalendar::BIRTHDAY_VAR_NAME.to_owned(),
                            name.to_owned(),
                        )])),
                    });
                } else {
                    warn!("unknown birthday event: {}", day.day);
                }
                continue;
            }
            // day.mission_type = deps.get_mission_type_by_tag(&day.mission_type);
            // day.faction = deps.get_faction(&day.faction);
            for event in day.events.iter_mut() {
                match event {
                    CalendarEvent::Challenge {
                        challenge,
                        title,
                        desc,
                        desc_vars,
                    } => {
                        if let Some(c) = deps.hex_calender.challenges.get(challenge) {
                            *title = Some(c.name.to_owned());
                            *desc = Some(c.description.to_owned());
                            *desc_vars = (!c.vars.is_empty()).then(|| c.vars.clone());
                        } else {
                            warn!("unknown challenge: {}", challenge);
                        }
                    }
                    CalendarEvent::Reward { reward, name } => {
                        let counted_gi = deps.find_game_item_counted(reward);
                        if counted_gi.1 == 1 {
                            *name = Some(counted_gi.0.clone());
                        } else {
                            *name = Some(format!("{} {}", counted_gi.1, counted_gi.0));
                        }
                    }
                    CalendarEvent::Upgrade {
                        upgrade,
                        name,
                        desc,
                        desc_vars,
                    } => {
                        if let Some(u) = deps.hex_calender.upgrades.get(upgrade) {
                            *name = Some(u.name.to_owned());
                            *desc = Some(u.description.to_owned());
                            *desc_vars = (!u.vars.is_empty()).then(|| u.vars.clone());
                        } else {
                            warn!("unknown upgrade: {}", upgrade);
                        }
                    }
                    CalendarEvent::Birthday { .. } => {}
                }
            }
        }
    }

    info!("fill_raw_world_state took {:?}", instant.elapsed());
    Ok(())
}

pub fn from_time(t: DateTime<Utc>, deps: &Deps) -> super::model::SteelPath {
    let start_time = Utc.with_ymd_and_hms(2020, 11, 16, 0, 0, 0).unwrap();
    let d = t - start_time;
    let sd = d.as_seconds_f64() as u64;
    let remain = sd % (8 * 7 * 24 * 60 * 60);
    let s_over = remain % (7 * 24 * 60 * 60);
    let index = (remain / (7 * 24 * 60 * 60)) as usize;
    let current_reward = deps.steel_path.rotation.get(index).unwrap().clone();
    let current_reward = SteelPathStoreItem {
        name: current_reward.display_name(deps),
        ..current_reward
    };

    let activation = t - Duration::seconds(s_over as i64);

    let expiry = activation + Days::new(7);

    let evergreen = deps
        .steel_path
        .evergreen
        .iter()
        .map(|item| SteelPathStoreItem {
            name: item.display_name(deps),
            ..item.clone()
        })
        .collect();

    super::model::SteelPath {
        activation,
        expiry,
        current_reward,
        evergreen,
    }
}

#[derive(Debug, Deserialize)]
pub struct Bundle {
    pub name: Option<String>,
    pub description: Option<String>,
    // icon: Vec<String>,
}

/// check or download files from remote
async fn check_update<P1: AsRef<Path> + Debug, P2: AsRef<Path>, U: IntoUrl>(
    url: U,
    file: P1,
    etag_file: P2,
    client: &Client,
) -> BizResult<()> {
    if !file.as_ref().exists() || !etag_file.as_ref().exists() {
        let resp = client
            .get(url)
            .timeout(std::time::Duration::from_secs(30))
            .send()
            .await?;
        let headers = resp.headers();
        if let Some(etag_header) = headers.get(ETAG) {
            std::fs::write(etag_file, etag_header.as_bytes())?;
        }
        std::fs::write(&file, resp.bytes().await?)?;
    } else {
        let mut req = client.get(url);
        if let Ok(etag) = std::fs::read_to_string(&etag_file) {
            req = req.header(IF_NONE_MATCH, etag);
        }

        let resp = req.send().await?;
        if resp.status() == StatusCode::NOT_MODIFIED {
            info!(?file, "no update")
        } else if resp.status() == StatusCode::OK {
            let headers = resp.headers();
            if let Some(etag_header) = headers.get(ETAG) {
                std::fs::write(etag_file, etag_header.as_bytes())?;
            }
            std::fs::write(&file, resp.bytes().await?)?;
            info!(?file, "update done");
        } else {
            warn!(?file, "update failed");
        }
    }
    Ok(())
}

const WF_PEP_BASE_URL: &str =
    "https://cdn.jsdelivr.net/gh/calamity-inc/warframe-public-export-plus@senpai/";

/// loads wf bundle data from local.
/// the data is borrowed from https://raw.githubusercontent.com/calamity-inc/warframe-public-export-plus/refs/heads/senpai/ExportBundles.json
pub async fn load_bundles<P: AsRef<Path>>(
    dir_path: P,
    client: &Client,
) -> BizResult<HashMap<String, Bundle>> {
    let url = format!("{}ExportBundles.json", WF_PEP_BASE_URL);

    let file = dir_path.as_ref().join("ExportBundles.json");
    let etag_file = dir_path.as_ref().join("ExportBundles.etag");
    check_update(url, &file, &etag_file, client).await?;
    let json = std::fs::read_to_string(file)?;
    let bundles: HashMap<String, Bundle> = serde_json::from_str(&json)?;
    Ok(bundles)
    // todo!("load_bundles")
}

#[allow(unused)]
#[derive(Debug, Deserialize)]
pub struct OtherItem {
    pub unique_name: String,
    /// 名称（历史遗留的中文）
    pub name: String,
    /// 名称的语言键，有它就优先用
    pub name_id: Option<String>,
    pub description: Option<String>,
    pub description_id: Option<String>,
}

/// other items for wegame wf
pub fn load_others<P: AsRef<Path>>(dir_path: P) -> BizResult<HashMap<String, OtherItem>> {
    let file = dir_path.as_ref().join("others.json");
    if file.exists() {
        let json = std::fs::read_to_string(file)?;
        let others: Vec<OtherItem> = serde_json::from_str(&json)?;
        let res = others
            .into_iter()
            .map(|o| (o.unique_name.clone(), o))
            .collect();
        Ok(res)
    } else {
        Ok(HashMap::new())
    }
}

// pub async fn load_deps<P1: AsRef<Path> + Display, P2: AsRef<Path> + Display>(
//     data_dir: P1,
//     cache_dir: P2,
//     client: &Client,
//     force_reload: bool,
// ) -> BizResult<()> {
//     {
//         let deps = G_DEPS.read().await;
//         if !force_reload && deps.is_initialized {
//             return Ok(());
//         }
//     }

//     let _guard = LOAD_DEPS_MUTEX.lock().await;

//     {
//         let deps = G_DEPS.read().await;
//         if !force_reload && deps.is_initialized {
//             return Ok(());
//         }
//     };

//     let dir = data_dir.as_ref();

//     let languages = load_languages(&data_dir)?;
//     let factions = load_factions(&data_dir)?;
//     let mission_types = load_mission_types(&data_dir)?;

//     let mut regions = load_regions(&data_dir, client).await?;
//     let regions_ex = load_regions_ex(&data_dir)?;
//     regions.extend(regions_ex);

//     let steel_path = load_steel_path(&data_dir)?;

//     let sortie_bosses = load_sortie_bosses(&data_dir)?;

//     let sortie_modifiers = load_sortie_modifiers(&data_dir)?;

//     let bundles = load_bundles(&data_dir, client).await?;

//     let others = load_others(&data_dir)?;

//     let flavour_ex = load_flavour_ex(&data_dir)?;

//     let the_circuit = load_the_circuit(&data_dir)?;

//     let conquests = load_conquests(&data_dir)?;

//     let hex_calender = load_hex_calendar(&data_dir)?;

//     let pe = PE::new(client, cache_dir, dir.join("wire.json"), &languages);
//     let (pe_data, pe_index) = pe.fetch_transform_all().await?;

//     let nightwave_challenges = build_nw_challenges(&pe_data)?;
//     {
//         let mut deps = G_DEPS.write().await;
//         *deps = Deps {
//             regions,
//             mission_types,
//             factions,
//             languages,
//             steel_path,
//             sortie_bosses,
//             sortie_modifiers,
//             pe_index,
//             pe_data,
//             nightwave_challenges,
//             bundles,
//             others,
//             flavour_ex,
//             the_circuit,
//             conquests,
//             hex_calender,
//             is_initialized: true,
//         };
//     }
//     Ok(())
// }

fn load_hex_calendar<P: AsRef<Path>>(dir_path: P) -> BizResult<HexCalendar> {
    let file = dir_path.as_ref().join("hex_calendar.json");
    if file.exists() {
        let json = std::fs::read_to_string(file)?;
        let the_circuit: HexCalendar = serde_json::from_str(&json)?;
        Ok(the_circuit)
    } else {
        Ok(HexCalendar::default())
    }
}

#[derive(Debug, Deserialize, Default)]
struct Conquests {
    variables: HashMap<String, SimplePair>,
    risks: HashMap<String, SimplePair>,
    deviations: Deviations,
}

#[derive(Debug, Deserialize)]
struct SimplePair {
    name: String,
    description: String,
}

#[derive(Debug, Deserialize, Default)]
struct Deviations {
    lab: HashMap<String, SimplePair>,
    hex: HashMap<String, SimplePair>,
}

fn load_conquests<P: AsRef<Path>>(dir_path: P) -> BizResult<Conquests> {
    let file = dir_path.as_ref().join("conquests.json");
    if file.exists() {
        let json = std::fs::read_to_string(file)?;
        let the_circuit: Conquests = serde_json::from_str(&json)?;
        Ok(the_circuit)
    } else {
        Ok(Conquests::default())
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct TheCircuit {
    #[serde(default = "Default::default")]
    warframes: HashMap<String, String>,

    #[serde(default = "Default::default")]
    incarnons: HashMap<String, String>,
}

impl TheCircuit {
    pub fn get_warframe_name(&self, name: &str, deps: &Deps) -> String {
        let unique_name = self.warframes.get(name);
        match unique_name {
            Some(unique_name) => {
                // deps.pe_data.get("Warframes");
                deps.find_game_item(unique_name)
            }
            None => {
                warn!("no such warframe: {name}");
                name.to_owned()
            }
        }
        // self.warframes.get(name).map(|s| s.as_str()).unwrap_or(name.to_owned())
    }

    pub fn get_incarnon_name(&self, name: &str, deps: &Deps) -> String {
        let unique_name = self.incarnons.get(name);
        match unique_name {
            Some(unique_name) => deps.find_game_item(unique_name),
            None => {
                warn!("no such incarnon: {name}");
                name.to_owned()
            }
        }
    }
}

fn load_the_circuit<P: AsRef<Path>>(dir_path: P) -> BizResult<TheCircuit> {
    const THE_CIRCUIT: &str = include_str!("../../../../data/the_circuit.json");

    let file = dir_path.as_ref().join("the_circuit.json");
    if !file.exists() {
        std::fs::write(&file, THE_CIRCUIT)?;
    }
    let json = std::fs::read_to_string(file)?;
    let the_circuit: TheCircuit = serde_json::from_str(&json)?;
    Ok(the_circuit)
}

fn build_nw_challenges(pe_data: &PublicExports) -> BizResult<NWChallenges> {
    let nw_cs = pe_data
        .get("SortieRewards")
        .and_then(|sr| sr.get("ExportNightwave"))
        .and_then(|nw| nw.get("challenges"));
    if let Some(cs) = nw_cs {
        let arr: Vec<NWChallenge> = serde_json::from_value(cs.clone())?;
        let data = arr
            .into_iter()
            .map(|c| (c.unique_name.clone(), c))
            .collect();
        Ok(NWChallenges(data))
    } else {
        Ok(NWChallenges::default())
    }
    // todo!()
}

#[allow(unused)]
#[derive(Debug, Deserialize)]
pub struct FlavourEx {
    pub name: String,
    pub description: String,
}

/// flavour not included in public exports
fn load_flavour_ex<P: AsRef<Path>>(dir_path: P) -> BizResult<HashMap<String, FlavourEx>> {
    let file = dir_path.as_ref().join("flavour_ex.json");

    if file.exists() {
        let file = File::open(file)?;
        let mut reader = BufReader::new(file);
        let json: HashMap<String, FlavourEx> = serde_json::from_reader(&mut reader)?;
        Ok(json)
    } else {
        Ok(HashMap::new())
    }
}

fn load_sortie_bosses<P: AsRef<Path>>(dir_path: P) -> BizResult<SortieBosses> {
    let file = dir_path.as_ref().join("sortie_bosses.json");
    if file.exists() {
        let file = File::open(file)?;
        let mut reader = BufReader::new(file);
        let json: Vec<SortieBoss> = serde_json::from_reader(&mut reader)?;
        let map = json
            .into_iter()
            .map(|k| (k.unique_name.clone(), k))
            .collect();
        Ok(SortieBosses(map))
    } else {
        Ok(SortieBosses::default())
    }
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct HexCalendar {
    /// the birthday date -> name map
    birthday: IndexMap<u16, String>,

    challenges: IndexMap<String, CalendarChallenge>,
    upgrades: IndexMap<String, CalendarUpgrade>,
}

impl HexCalendar {
    pub const BIRTHDAY_TITLE: &'static str = "/Lotus/Language/1999/BirthdayUpcomingTitle";
    pub const BIRTHDAY_DESC: &'static str = "/Lotus/Language/1999/BirthdayUpcomingDesc";
    pub const BIRTHDAY_VAR_NAME: &'static str = "NAME";
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct CalendarChallenge {
    pub name: String,
    pub description: String,
    #[serde(
        default = "Default::default",
        skip_serializing_if = "HashMap::is_empty"
    )]
    pub vars: HashMap<String, String>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct CalendarUpgrade {
    pub name: String,
    pub description: String,
    #[serde(
        default = "Default::default",
        skip_serializing_if = "HashMap::is_empty"
    )]
    pub vars: HashMap<String, String>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct SortieModifier {
    /// 语言键；插值参数在 `vars` 里，由前端按当前语言套模板
    pub name: String,
    pub description: String,
    #[serde(
        default = "Default::default",
        skip_serializing_if = "HashMap::is_empty"
    )]
    pub vars: HashMap<String, String>,
}

fn load_sortie_modifiers<P: AsRef<Path>>(
    dir_path: P,
) -> BizResult<IndexMap<String, SortieModifier>> {
    let file = dir_path.as_ref().join("sortie_modifiers.json");
    if file.exists() {
        let file = File::open(file)?;
        let mut reader = BufReader::new(file);
        let json: IndexMap<String, SortieModifier> = serde_json::from_reader(&mut reader)?;
        Ok(json)
    } else {
        Ok(IndexMap::new())
    }
}

pub(super) fn save_sortie_modifiers<P: AsRef<Path>>(
    dir_path: P,
    modifiers: &IndexMap<String, SortieModifier>,
) -> BizResult<()> {
    if modifiers.is_empty() {
        return Ok(());
    }
    let file = dir_path.as_ref().join("sortie_modifiers.json");
    let json = serde_json::to_string_pretty(modifiers)?;
    fs::write(file, json)?;
    Ok(())
}

/// mission types from
fn load_mission_types<P: AsRef<Path>>(dir: P) -> BizResult<MissionTypes> {
    let file = dir.as_ref().join("mission_types.json");
    if fs::exists(&file)? {
        let mut file = File::open(file)?;
        let mut reader = BufReader::new(&mut file);
        let res: Vec<MissionType> = serde_json::from_reader(&mut reader)?;
        Ok(MissionTypes::new(res))
        // Ok(res)
    } else {
        info!("no mission_types.json found, using default");
        Ok(MissionTypes::default())
    }
}

fn load_factions<P: AsRef<Path>>(dir: P) -> BizResult<HashMap<String, FactionInfo>> {
    let file = dir.as_ref().join("factions.json");
    if fs::exists(&file)? {
        let mut file = File::open(file)?;
        let mut reader = BufReader::new(&mut file);
        let res: Vec<FactionInfo> = serde_json::from_reader(&mut reader)?;
        let res = res.into_iter().map(|k| (k.key.clone(), k)).collect();
        Ok(res)
    } else {
        info!("no factions.json found, using default");
        Ok(HashMap::new())
    }
}

// load regions from public export plus
// see https://github.com/calamity-inc/warframe-public-export-plus/blob/senpai/ExportRegions.json
async fn load_regions<P: AsRef<Path>>(
    dir: P,
    client: &Client,
) -> BizResult<HashMap<String, Region>> {
    let url = format!("{}/ExportRegions.json", WF_PEP_BASE_URL);
    let regions_file = dir.as_ref().join("ExportRegions.json");
    let etag_file = dir.as_ref().join("ExportRegions.etag");
    check_update(url, &regions_file, &etag_file, client).await?;

    let mut file = File::open(regions_file)?;
    let mut reader = BufReader::new(&mut file);
    let json: HashMap<String, Region> = serde_json::from_reader(&mut reader)?;

    Ok(json)
}

//  some additional regions we add
fn load_regions_ex<P: AsRef<Path>>(dir: P) -> BizResult<HashMap<String, Region>> {
    let ex_file = dir.as_ref().join("regions_ex.json");
    if !fs::exists(&ex_file)? {
        const REGIONS_EX: &str = include_str!("../../../../data/regions_ex.json");
        std::fs::write(&ex_file, REGIONS_EX)?;
    }
    let mut file = File::open(&ex_file)?;
    let mut reader = BufReader::new(&mut file);
    let json: HashMap<String, Region> = serde_json::from_reader(&mut reader)?;
    Ok(json)
}

/// Sub-directory (inside the deps cache dir) holding the downloaded in-game
/// language tables, one directory per [`GameLang`].
const LANG_RESOURCE_CACHE_DIR: &str = "lang";

/// Cache directory holding the downloaded language table of `lang`.
fn lang_cache_dir<P: AsRef<Path>>(cache_dir: P, lang: GameLang) -> PathBuf {
    cache_dir
        .as_ref()
        .join(LANG_RESOURCE_CACHE_DIR)
        .join(lang.id())
}

/// File name the canonical CN table was persisted under before tables were
/// named per language.
const LEGACY_LANG_FILE: &str = "lang.json";

/// Read the game language table of `lang` from the deps data directory.
///
/// The tables are **not** kept in memory: they live in `data/lang.<id>.json`
/// and are read when a caller actually needs them (an export transform, a
/// language search, a key lookup), then dropped again — a table is ~18 MB of
/// JSON, and the backend itself is language neutral.
///
/// The canonical WeGame Chinese table falls back to the historical
/// `data/lang.json`, so an existing deployment keeps working until the next
/// sync rewrites it under the new name.
pub fn read_lang_table<P: AsRef<Path>>(
    dir: P,
    lang: GameLang,
) -> BizResult<IndexMap<String, String>> {
    let dir = dir.as_ref();
    let mut path = dir.join(lang.table_file_name());
    if !fs::exists(&path)? && lang == GameLang::CnZh {
        let legacy = dir.join(LEGACY_LANG_FILE);
        if fs::exists(&legacy)? {
            info!("using the legacy {LEGACY_LANG_FILE} for the CN language table");
            path = legacy;
        }
    }

    if !fs::exists(&path)? {
        info!(
            "no {} on disk, using an empty table",
            lang.table_file_name()
        );
        return Ok(IndexMap::new());
    }

    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    Ok(serde_json::from_reader(&mut reader)?)
}

/// Read the canonical WeGame Chinese table (`data/lang.cn_zh.json`).
pub fn read_cn_lang_table<P: AsRef<Path>>(dir: P) -> BizResult<IndexMap<String, String>> {
    read_lang_table(dir, GameLang::CnZh)
}

/// Language table used for the wire cross-reference: the international
/// (Steam / DE) Chinese table, which lines up with the international public
/// export (unlike the CN/wegame game language).
///
/// The table is read from the game resources (and cached on disk, shared with
/// the `intl_zh` game language). It is used while the wire map is regenerated
/// and dropped right after, so it never stays resident.
///
/// Returns `None` on failure; the wire generation then falls back to the
/// WeGame Chinese table, which is what the deps data already holds.
async fn fetch_wire_lang(client: &Client, cache_dir: &Path) -> Option<IndexMap<String, String>> {
    let dir = lang_cache_dir(cache_dir, GameLang::IntlZh);
    match wf_cache::fetch_languages(client, dir, GameLang::IntlZh).await {
        Ok(langs) if !langs.is_empty() => Some(langs),
        Ok(_) => {
            warn!("international wire language table is empty");
            None
        }
        Err(err) => {
            warn!("failed to fetch international wire language: {err}");
            None
        }
    }
}

/// The other game language tables, read from disk when they have been synced.
///
/// Used to reject a template a client could not resolve in another language;
/// a missing table simply does not constrain the search.
fn read_other_lang_tables<P: AsRef<Path>>(
    dir: P,
    skip: GameLang,
) -> Vec<(GameLang, IndexMap<String, String>)> {
    let mut out = Vec::new();
    for lang in GameLang::ALL {
        if lang == skip {
            continue;
        }
        match read_lang_table(&dir, lang) {
            Ok(table) if !table.is_empty() => out.push((lang, table)),
            Ok(_) => info!("no {} language table on disk yet", lang.id()),
            Err(err) => warn!("failed to read {} language table: {err}", lang.id()),
        }
    }
    out
}

/// Persist the table of `lang` into the deps data directory.
pub fn save_langs_for<P: AsRef<Path>>(
    dir: P,
    lang: GameLang,
    langs: &IndexMap<String, String>,
) -> BizResult<()> {
    if langs.is_empty() {
        return Ok(());
    }
    let file = dir.as_ref().join(lang.table_file_name());
    let json = serde_json::to_string(langs)?;
    fs::write(file, json)?;
    Ok(())
}

fn load_steel_path<P: AsRef<Path>>(dir: P) -> BizResult<SteelPath> {
    let file = dir.as_ref().join("steel_path.json");
    if fs::exists(&file)? {
        let mut file = File::open(file)?;
        let mut reader = BufReader::new(&mut file);
        let res: SteelPath = serde_json::from_reader(&mut reader)?;
        Ok(res)
    } else {
        info!("no steel_path.json found, using default");
        Ok(SteelPath::default())
    }
}

#[derive(Debug, Deserialize)]
pub struct SortieBoss {
    unique_name: String,
    name: String,
    /// 语言键（`sortie_bosses.json` 里已有 `name_id`，`name` 是历史遗留的中文）
    name_id: Option<String>,
}

#[derive(Debug, Default)]
pub struct SortieBosses(HashMap<String, SortieBoss>);

impl Deref for SortieBosses {
    type Target = HashMap<String, SortieBoss>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Debug, Deserialize)]
pub struct NWChallenge {
    #[serde(rename = "uniqueName")]
    unique_name: String,

    name: String,

    description: String,

    required: u32,

    standing: u32,
}

#[derive(Debug, Default)]
pub struct NWChallenges(HashMap<String, NWChallenge>);
impl Deref for NWChallenges {
    type Target = HashMap<String, NWChallenge>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

// #[derive(Debug, Default, Clone)]
// pub struct DepState {
//     inner: Arc<RwLock<DepStateInner>>,
// }

#[bon]
impl DepState {
    #[builder]
    pub fn new<P1: AsRef<Path> + Display, P2: AsRef<Path> + Display>(
        data_dir: P1,
        cache_dir: P2,
        client: Client,
    ) -> Self {
        Self {
            deps: RwLock::new(Deps::default()),
            initializing: Mutex::new(()),
            data_dir: data_dir.as_ref().to_path_buf(),
            cache_dir: cache_dir.as_ref().to_path_buf(),
            client,
            lang_indexes: std::sync::Mutex::new(HashMap::new()),
        }
    }
}

#[derive(Debug, Default)]
pub struct DepState {
    pub(super) deps: RwLock<Deps>,
    initializing: Mutex<()>,
    data_dir: PathBuf,
    cache_dir: PathBuf,
    client: Client,
    /// Search indexes of the game language tables, keyed by
    /// `(lang id, table length)`.
    ///
    /// The index itself lives on disk (`cache/search/<lang>/`) and is memory
    /// mapped, so keeping the *handle* alive is cheap; what this avoids is
    /// re-opening it and re-reading the language table on every search. A
    /// regenerated table changes its length, which misses the cache and rebuilds,
    /// so an entry can not go stale.
    lang_indexes: std::sync::Mutex<HashMap<(String, usize), LangIndex>>,
}

impl DepState {
    pub async fn get_deps(&self) -> RwLockReadGuard<'_, Deps> {
        // ensure deps are loaded
        let _ = self.load_deps().await;
        self.deps.read().await
    }

    /// Read access to the loaded deps (the lock is held while the guard lives).
    pub async fn read_deps(&self) -> RwLockReadGuard<'_, Deps> {
        self.deps.read().await
    }

    /// Directory the persisted deps data (`lang.<id>.json`, `wire.json`, ...)
    /// lives in.
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    async fn load_deps_inner(&self, force: bool) -> BizResult<()> {
        let _guard = self.initializing.lock().await;

        // check if deps are already loaded
        {
            let deps = &self.deps.read().await;
            if !force && deps.is_initialized {
                return Ok(());
            }
        }

        let data_dir = &self.data_dir;
        let client = &self.client;
        let cache_dir = &self.cache_dir;

        let dir = data_dir;

        let factions = load_factions(data_dir)?;
        let mission_types = load_mission_types(data_dir)?;

        let mut regions = load_regions(data_dir, client).await?;
        let regions_ex = load_regions_ex(data_dir)?;
        regions.extend(regions_ex);

        let steel_path = load_steel_path(data_dir)?;

        let sortie_bosses = load_sortie_bosses(data_dir)?;

        let sortie_modifiers = load_sortie_modifiers(data_dir)?;

        let bundles = load_bundles(data_dir, client).await?;

        let others = load_others(data_dir)?;

        let flavour_ex = load_flavour_ex(data_dir)?;

        let the_circuit = load_the_circuit(data_dir)?;

        let conquests = load_conquests(data_dir)?;

        let hex_calender = load_hex_calendar(data_dir)?;

        // The public export is the international one, so cross-reference it with
        // the international Chinese language table (not the CN/wegame one). Every
        // language table below is read for this transform only and dropped again
        // when it returns: the deps never keep one resident.
        let wire_lang = fetch_wire_lang(client, cache_dir).await;
        let table = match &wire_lang {
            Some(table) => table.clone(),
            None => read_cn_lang_table(data_dir)?,
        };
        let lang_id = if wire_lang.is_some() {
            GameLang::IntlZh.id()
        } else {
            GameLang::CnZh.id()
        };
        let other_tables_owned = read_other_lang_tables(
            data_dir,
            GameLang::from_id(lang_id).unwrap_or(GameLang::CnZh),
        );
        let other_tables: Vec<&IndexMap<String, String>> =
            other_tables_owned.iter().map(|(_, table)| table).collect();

        let (pe_data, pe_index) = {
            let pe = PE::new(client, cache_dir, dir.join("wire.json"), &table)
                .with_wire_refresh(true)
                .with_wire_lang(wire_lang.as_ref())
                .with_wire_langs(lang_id, &other_tables);
            pe.fetch_transform_all().await?
        };
        // the language tables are no longer needed, release them
        drop(other_tables);
        drop(other_tables_owned);
        drop(wire_lang);
        drop(table);

        let nightwave_challenges = build_nw_challenges(&pe_data)?;

        {
            let mut deps = self.deps.write().await;

            *deps = Deps {
                regions,
                mission_types,
                factions,
                steel_path,
                sortie_bosses,
                sortie_modifiers,
                pe_index,
                pe_data,
                nightwave_challenges,
                bundles,
                others,
                flavour_ex,
                the_circuit,
                conquests,
                hex_calender,
                is_initialized: true,
            };
        }

        Ok(())
    }

    pub async fn load_deps(&self) -> BizResult<()> {
        self.load_deps_inner(false).await?;

        Ok(())
    }

    pub async fn force_load_deps(&self) -> BizResult<()> {
        self.load_deps_inner(true).await?;

        Ok(())
    }

    /// Directory used by caches (search index, downloaded game resources, ...).
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// The language table of `lang`, read from `data/lang.<id>.json` **on
    /// demand**.
    ///
    /// Nothing caches the result: a table is ~18 MB of JSON and the backend is
    /// language neutral, so a caller reads it, uses it and lets it go.
    pub fn language_table(&self, lang: GameLang) -> BizResult<IndexMap<String, String>> {
        read_lang_table(&self.data_dir, lang)
    }

    /// The full-text search index of `lang`, built (or opened) on demand.
    ///
    /// The index lives on disk and is memory mapped, so the handle is kept for
    /// the next request; the language *table* is not kept, so a search still
    /// reads it to map a hit back to its text. Returns the table together with
    /// the index so the caller does a single read.
    pub fn language_index(
        &self,
        lang: GameLang,
    ) -> BizResult<(
        IndexMap<String, String>,
        std::sync::MutexGuard<'_, HashMap<(String, usize), LangIndex>>,
    )> {
        let table = self.language_table(lang)?;
        let mut indexes = self
            .lang_indexes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let key = (lang.id().to_owned(), table.len());
        if !indexes.contains_key(&key) {
            let dir = self.cache_dir.join("search").join(lang.id());
            let index =
                LangIndex::ensure(&dir, table.iter().map(|(k, v)| (k.as_str(), v.as_str())))
                    .map_err(|e| {
                        BizError::custom(format!("failed to build the search index: {e}"))
                    })?;
            // one entry per language is enough; a regenerated table replaces it
            indexes.retain(|(id, _), _| id != lang.id());
            indexes.insert(key, index);
        }

        Ok((table, indexes))
    }

    /// Drop the cached search index of a language whose table was regenerated.
    pub fn invalidate_language_index(&self, lang: GameLang) {
        let mut indexes = self
            .lang_indexes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        indexes.retain(|(id, _), _| id != lang.id());
    }

    /// Fetch the in-game language table of `lang` from its game CDN and persist
    /// it to `data/lang.<id>.json`.
    ///
    /// This is the on-demand counterpart of the periodic `LangSyncJob`. The
    /// table is written to disk, not held in memory.
    pub async fn generate_language(&self, lang: GameLang) -> BizResult<usize> {
        let cache_dir = lang_cache_dir(&self.cache_dir, lang);
        let langs = wf_cache::fetch_languages(&self.client, cache_dir, lang)
            .await
            .map_err(|e| BizError::custom(format!("fetch {} languages failed: {e}", lang.id())))?;

        if langs.is_empty() {
            return Err(BizError::custom(format!(
                "parsed an empty {} language table",
                lang.id()
            )));
        }

        let count = langs.len();
        save_langs_for(&self.data_dir, lang, &langs)?;
        // the new table has a different length, so the cached index is stale
        self.invalidate_language_index(lang);

        info!("generated {count} {} language entries", lang.id());
        Ok(count)
    }

    /// Fetch every supported game language table.
    ///
    /// The fetches run concurrently so the whole sync fits inside the job
    /// timeout. A per-language failure does not lose the languages that did
    /// succeed, but the overall call still returns an error so the scheduler
    /// retries it with backoff.
    pub async fn generate_all_languages(&self) -> BizResult<Vec<(GameLang, usize)>> {
        let futs = GameLang::ALL
            .into_iter()
            .map(|lang| async move { (lang, self.generate_language(lang).await) });
        let results = futures_util::future::join_all(futs).await;

        let mut ok = Vec::new();
        let mut errors = Vec::new();
        for (lang, res) in results {
            match res {
                Ok(count) => ok.push((lang, count)),
                Err(err) => {
                    warn!("failed to sync {} language table: {err}", lang.id());
                    errors.push(format!("{}: {err}", lang.id()));
                }
            }
        }
        if errors.is_empty() {
            Ok(ok)
        } else {
            Err(BizError::custom(format!(
                "failed to sync {} language table(s): {}",
                errors.len(),
                errors.join("; ")
            )))
        }
    }
}

/// 有语言键就用键，否则退回历史遗留的文本。
///
/// 世界状态的文本要语言无关：数据文件里带 `*_id` 的一律优先取键，由前端按当前
/// 语言解析；没有键的（大多是 WeGame 专属自定义文案）只能用原文。
fn key_or_text(key: &Option<String>, text: &str) -> String {
    key.as_deref()
        .filter(|k| !k.is_empty())
        .unwrap_or(text)
        .to_owned()
}

#[derive(Debug, Default)]
pub struct Deps {
    /// Mission types
    mission_types: MissionTypes,

    /// Factions
    factions: HashMap<String, FactionInfo>,

    /// regions from public export
    regions: HashMap<String, Region>,

    /// steel path rewards manually collected
    steel_path: SteelPath,

    /// reverse map for public exports
    pe_index: ReverseMap,

    /// public exports
    pe_data: PublicExports,

    /// sortie bosses manually collected
    sortie_bosses: SortieBosses,

    pub(super) sortie_modifiers: IndexMap<String, SortieModifier>,

    /// nightwave challenges
    /// this field is extracted from `pe_data`
    nightwave_challenges: NWChallenges,

    /// bundles in game
    bundles: HashMap<String, Bundle>,

    others: HashMap<String, OtherItem>,

    flavour_ex: HashMap<String, FlavourEx>,

    /// the circuit rewards map
    the_circuit: TheCircuit,

    /// the conquest data
    conquests: Conquests,

    /// hex calender
    hex_calender: HexCalendar,

    /// flag for initialization
    /// used to prevent reloading
    is_initialized: bool,
}

impl Deps {
    /// The processed public export data (`category -> value`).
    pub fn public_exports(&self) -> &PublicExports {
        &self.pe_data
    }

    /// Whether the deps have been loaded at least once.
    ///
    /// Everything else is empty until then, so a publisher that runs too early
    /// would replace the live data set with an empty one.
    pub fn is_initialized(&self) -> bool {
        self.is_initialized
    }

    pub fn get_nightwave_challenge(&self, key: &str) -> Option<&NWChallenge> {
        self.nightwave_challenges.get(key)
    }

    pub fn get_mission_type_by_tag(&self, key: &str) -> String {
        if let Some(mt) = self.mission_types.by_tag(key)
            && let Some(name) = mt.name.as_ref()
        {
            name.to_owned()
        } else {
            warn!("no mission type for {}", key);
            key.to_owned()
        }
    }

    #[allow(unused)]
    pub fn get_mission_type_by_id(&self, id: u8) -> String {
        if let Some(mt) = self.mission_types.by_id(id)
            && let Some(name) = mt.name.as_ref()
        {
            name.to_owned()
        } else {
            "Unknown".to_owned()
        }
    }

    pub fn get_faction(&self, key: &str) -> String {
        if let Some(f) = self.factions.get(key) {
            // 派系名优先用语言键，由前端按当前语言解析
            key_or_text(&f.name_id, &f.name)
        } else {
            warn!("no faction for {}", key);
            key.to_owned()
        }
    }

    /// Get a region info, return None if no region is found
    pub fn get_region(&self, key: &str) -> Option<&Region> {
        let region = self.regions.get(key);

        if region.is_none() {
            warn!("no region for {}", key);
        }
        region
    }

    /// Get a sortie boss name, return the key if no boss is found
    pub fn get_sortie_boss_name(&self, key: &str) -> String {
        if let Some(boss) = self.sortie_bosses.get(key) {
            // `name` 是历史遗留的中文，优先用语言键
            key_or_text(&boss.name_id, &boss.name)
        } else {
            warn!("no sortie boss for {}", key);
            key.to_owned()
        }
    }

    pub fn get_sortie_modifier(&self, key: &str) -> Option<&SortieModifier> {
        self.sortie_modifiers.get(key)
    }

    fn find_bundle(&self, unique_name: &str) -> Option<Bundle> {
        self.bundles.get(unique_name).map(|b| Bundle {
            name: b.name.clone(),
            description: b.description.clone(),
        })
    }

    /// Find a game item name by unique name
    pub fn find_game_item(&self, unique_name: &str) -> String {
        let unique_name = if unique_name.starts_with("/Lotus/StoreItems") {
            unique_name.replace("/Lotus/StoreItems", "/Lotus")
        } else {
            unique_name.to_owned()
        };

        if let Some(f) = self.flavour_ex.get(&unique_name) {
            return f.name.to_owned();
        }

        if let Some(o) = self.others.get(&unique_name) {
            return key_or_text(&o.name_id, &o.name);
        }

        // find in bundle first
        if let Some(b) = self.find_bundle(&unique_name) {
            // return b.name;
            if let Some(n) = b.name {
                return n;
            }
            warn!("bundle name not found for {}", unique_name);
            return unique_name;
        }

        let rei = self.pe_index.get(&unique_name);

        if let Some(rei) = rei
            && let Some(obj) = self.pe_data.get(&rei.category)
            && let Some(arr) = get_opt_array(obj, &rei.prop).unwrap()
            && let Some(item) = arr.get(rei.index)
        {
            let s = get_str(item, "name").unwrap_or_default();
            return s.to_owned();
        }
        warn!(unique_name, "item not found!");

        unique_name
    }

    /// Find a game item name by unique name
    /// Currently only fusion bundles has count property
    pub fn find_game_item_counted(&self, unique_name: &str) -> (String, u32) {
        let unique_name = unique_name.replace("/Lotus/StoreItems", "/Lotus");

        if let Some(f) = self.flavour_ex.get(&unique_name) {
            return (f.name.to_owned(), 1);
        }

        if let Some(o) = self.others.get(&unique_name) {
            return (key_or_text(&o.name_id, &o.name), 1);
        }

        // find in bundle first
        if let Some(b) = self.find_bundle(&unique_name) {
            // return b.name;
            if let Some(n) = b.name {
                return (n, 1);
            }
            warn!("bundle name not found for {}", unique_name);
            return (unique_name, 1);
        }

        let rei = self.pe_index.get(&unique_name);

        if let Some(rei) = rei
            && let Some(obj) = self.pe_data.get(&rei.category)
            && let Some(arr) = get_opt_array(obj, &rei.prop).unwrap()
            && let Some(item) = arr.get(rei.index)
        {
            let s = get_str(item, "name").unwrap();
            // fusion bundle has a fusionPoints property
            if unique_name.starts_with("/Lotus/Upgrades/Mods/FusionBundles") {
                let count = get_u64(item, "fusionPoints").unwrap();
                (s.to_owned(), count as u32)
            } else {
                (s.to_owned(), 1)
            }
        } else {
            warn!(unique_name, "item not found!");
            (unique_name.to_owned(), 1)
        }
    }
}

#[derive(Debug, Deserialize, Default)]
struct SteelPath {
    rotation: Vec<SteelPathStoreItem>,
    evergreen: Vec<SteelPathStoreItem>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct SteelPathStoreItem {
    unique_name: String,
    /// 手写展示名（历史遗留的中文，数量前缀也拼在里面）
    name: String,
    /// 展示名的语言键；`unique_name` 解析不出来时（`/Endo`、空条目）用它
    name_id: Option<String>,
    count: u32,
    cost: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    weekly_limit: Option<u32>,
}

impl SteelPathStoreItem {
    /// 展示名：手写键最权威（有些名字在语言表里对应多个键、无法自动判定）；没有键
    /// 就按 `unique_name` 解析（现在是内部语言键），解析不出来（`/Endo`、空条目）
    /// 才退回手写中文。数量前缀由前端按负载里的 `count` 拼。
    fn display_name(&self, deps: &Deps) -> String {
        if let Some(id) = self.name_id.as_deref().filter(|id| !id.is_empty()) {
            return id.to_owned();
        }
        if self.unique_name.starts_with("/Lotus") {
            let resolved = deps.find_game_item(&self.unique_name);
            if resolved != self.unique_name {
                return resolved;
            }
        }
        self.name.clone()
    }
}

#[derive(Debug, Deserialize)]
struct FactionInfo {
    /// 派系内部唯一标识
    key: String,
    /// 派系名称（历史遗留的中文）
    name: String,
    /// 派系名称的语言键，有它就优先用
    name_id: Option<String>,
}

#[allow(unused)]
#[serde_as]
#[derive(Debug, Deserialize)]
pub struct Region {
    /// region unique name
    // #[serde(rename = "uniqueName")]
    // unique_name: String,

    /// region display name
    #[serde(rename = "name")]
    name: String,
    #[serde(rename = "systemIndex")]
    system_index: u8,
    #[serde(rename = "systemName")]
    system_name: String,

    #[serde_as(as = "TryFromInto<u8>")]
    #[serde(rename = "nodeType")]
    node_type: NodeType,
    #[serde(rename = "masteryReq")]
    mastery_req: u8,

    // #[serde(rename = "missionIndex")]
    // mission_index: u8,
    #[serde(rename = "missionType")]
    mission_type: String,

    #[serde(rename = "missionName")]
    mission_name: String,

    #[serde(rename = "faction")]
    faction: Option<String>,

    // #[serde_as(as = "TryFromInto<u8>")]
    // #[serde(rename = "factionIndex", default = "Default::default")]
    // faction_index: FactionIndex,
    #[serde(rename = "minEnemyLevel")]
    min_enemy_level: u32,
    #[serde(rename = "maxEnemyLevel")]
    max_enemy_level: u32,
    // #[serde(rename = "isArchwing", default = "Default::default")]
    // is_archwing: bool,
}

impl Region {
    /// 节点显示名：`名称(星球)`。
    ///
    /// 两段都保持语言键，由前端按当前语言解析；游戏语言表里没有这条格式的模板
    /// （查过），所以括号沿用原来的写法。
    pub fn with_plant(&self) -> String {
        format!("{}({})", self.name, self.system_name)
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct MissionType {
    id: u8,
    tag: String,
    name: Option<String>,
}

#[derive(Debug, Default)]
pub struct MissionTypes {
    pub mission_types: Vec<MissionType>,
    pub id_index: HashMap<u8, usize>,
    pub tag_index: HashMap<String, usize>,
}
impl MissionTypes {
    pub fn new(mission_types: Vec<MissionType>) -> Self {
        let index = mission_types
            .iter()
            .enumerate()
            .map(|(i, m)| (m.id, i))
            .collect::<HashMap<_, _>>();
        let tag_index = mission_types
            .iter()
            .enumerate()
            .map(|(i, m)| (m.tag.clone(), i))
            .collect::<HashMap<_, _>>();
        MissionTypes {
            mission_types,
            id_index: index,
            tag_index,
        }
    }

    pub fn by_id(&self, id: u8) -> Option<&MissionType> {
        self.id_index.get(&id).map(|i| &self.mission_types[*i])
    }

    pub fn by_tag(&self, tag: &str) -> Option<&MissionType> {
        self.tag_index.get(tag).map(|i| &self.mission_types[*i])
    }
}

#[derive(Debug)]
#[repr(u8)]
pub enum NodeType {
    Normal = 0,
    Arena = 1,
    Pvp = 2,
    Hub = 3,
    DarkSector = 4,
    Room = 6,
    Junction = 7,
}

impl From<NodeType> for u8 {
    fn from(value: NodeType) -> Self {
        value as u8
    }
}

#[derive(Debug)]
pub struct ParseNodeTypeError(u8);

impl Display for ParseNodeTypeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Invalid node type: {}", self.0)
    }
}

impl TryFrom<u8> for NodeType {
    type Error = ParseNodeTypeError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(NodeType::Normal),
            1 => Ok(NodeType::Arena),
            2 => Ok(NodeType::Pvp),
            3 => Ok(NodeType::Hub),
            4 => Ok(NodeType::DarkSector),
            6 => Ok(NodeType::Room),
            7 => Ok(NodeType::Junction),
            _ => Err(ParseNodeTypeError(value)),
        }
    }
}

#[derive(Debug, Default)]
#[repr(u8)]
pub enum FactionIndex {
    /// 克隆尼 0
    Grineer,
    /// 科普斯 1
    Corpus,
    /// 感染者 2
    Infasted,
    /// 堕落者 3
    Orokin,
    /// 血色面纱 4
    RedVeil,
    /// 灵煞 5
    Sentient,
    /// 合一众 6
    Narmer,
    /// 低语者 7
    TheMurmur,
    /// 炽蛇军 8
    Scaldra,
    /// 科腐者 9
    Techrot,
    /// 禁卫 10 仅在双衍王境中出现
    Duviri,

    Tenno,
    #[default]
    Unknown = 255,
}

impl From<FactionIndex> for u8 {
    fn from(value: FactionIndex) -> Self {
        value as u8
    }
}

pub struct ParseFactionError(u8);

impl Display for ParseFactionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Invalid faction: {}", self.0)
    }
}

impl TryFrom<u8> for FactionIndex {
    type Error = ParseFactionError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(FactionIndex::Grineer),
            1 => Ok(FactionIndex::Corpus),
            2 => Ok(FactionIndex::Infasted),
            3 => Ok(FactionIndex::Orokin),
            4 => Ok(FactionIndex::RedVeil),
            5 => Ok(FactionIndex::Sentient),
            6 => Ok(FactionIndex::Narmer),
            7 => Ok(FactionIndex::TheMurmur),
            8 => Ok(FactionIndex::Scaldra),
            9 => Ok(FactionIndex::Techrot),
            10 => Ok(FactionIndex::Duviri),
            11 => Ok(FactionIndex::Tenno),
            _ => Err(ParseFactionError(value)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use tracing::Level;

    use super::*;

    #[tokio::test]
    #[ignore = "network + local game cache; use PE::transform_fetched for hermetic pipeline tests"]
    async fn test_parse_raw_world_state() -> eyre::Result<()> {
        tracing_subscriber::fmt()
            .with_max_level(Level::DEBUG)
            .init();

        let mut file = File::open("./tests/samples/full/ws_wg_org-20260924.json").unwrap();
        let mut raw = serde_json::from_reader::<_, RawWorldState>(&mut file).unwrap();
        let client = Client::new();

        let dep_state = DepState::builder()
            .cache_dir("../cache")
            .data_dir("../data")
            .client(client)
            .build();

        dep_state.load_deps().await.unwrap();

        let deps = dep_state.deps.read().await;
        fill_raw_world_state(&mut raw, &deps).await?;

        // How language neutral the export itself is — this is what gets published.
        let export_text = serde_json::to_string(deps.public_exports())?;
        println!(
            "export: key refs {}, CJK chars {}",
            export_text.matches("/Lotus/Language/").count(),
            export_text
                .matches(|c: char| ('\u{4e00}'..='\u{9fff}').contains(&c))
                .count()
        );

        // 语言无关化：文本值留内部语言键，由前端按当前语言解析
        let text = serde_json::to_value(&raw)?.to_string();
        let keys = text.matches("/Lotus/Language/").count();
        let cjk = text
            .matches(|c: char| ('\u{4e00}'..='\u{9fff}').contains(&c))
            .count();
        println!("language keys: {keys}, leftover CJK chars: {cjk}");

        assert!(keys > 0, "the payload should carry language keys");
        // 这些字段已经完全键化，不该再出现中文。剩下的中文只应来自三类有意保留的
        // 地方：Events[].Messages / Alerts[].descText（服务器下发文本）、
        // SteelPath（手写文件里的拼接名）、FeaturedGuilds（玩家公会名），以及
        // 无法唯一映射的拼接名（遗物名等）。
        let value = serde_json::to_value(&raw)?;
        for field in [
            "Goals",
            "Invasions",
            "SeasonInfo",
            "EndlessXpSchedule",
            "Conquests",
        ] {
            let cjk = value[field]
                .to_string()
                .matches(|c: char| ('\u{4e00}'..='\u{9fff}').contains(&c))
                .count();
            assert_eq!(cjk, 0, "{field} should not carry Chinese any more");
        }
        // 方便逐轮核对残留中文：把中性化后的负载写到临时文件
        std::fs::write(
            std::env::temp_dir().join("wf_ws_neutral.json"),
            serde_json::to_vec(&raw)?,
        )?;
        // 诊断：中文还留在哪些顶层字段里
        if let Some(obj) = serde_json::to_value(&raw)?.as_object() {
            let mut rows: Vec<(usize, String)> = obj
                .iter()
                .map(|(k, v)| {
                    let n = v
                        .to_string()
                        .matches(|c: char| ('\u{4e00}'..='\u{9fff}').contains(&c))
                        .count();
                    (n, k.clone())
                })
                .filter(|(n, _)| *n > 0)
                .collect();
            rows.sort_unstable_by(|a, b| b.0.cmp(&a.0));
            println!("CJK by field: {rows:?}");
        }
        // 节点名是 `名称(星球)`，两段各是一个键
        assert!(
            text.contains("(/Lotus/Language/"),
            "the composite node name should keep both keys"
        );
        Ok(())
    }
}
