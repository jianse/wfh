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
                node_name: Some(deps.get_language(&region.name)),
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
        goal.desc = deps.get_language(&goal.desc);

        // goal's node
        if let Some(node) = goal.node.as_mut()
            && let Some(region) = deps.get_region(node)
        {
            *node = region.with_plant(deps);
        };

        // only exist in "GhoulEmergence"
        if let Some(victim_node) = goal.victim_node.as_mut()
            && let Some(region) = deps.get_region(victim_node)
        {
            *victim_node = region.with_plant(deps);
        };

        // goal's tooltip actually is goal's desc
        if let Some(tooltip) = goal.tooltip.as_mut() {
            *tooltip = deps.get_language(tooltip);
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
            alert.mission_info.location = region.with_plant(deps);
        };

        // alert.mission_info.mission_type
        alert.mission_info.mission_type =
            deps.get_mission_type_by_tag(&alert.mission_info.mission_type);

        if let Some(desc_text) = alert.mission_info.desc_text.as_mut() {
            *desc_text = deps.get_language(desc_text);
        }
        // translate alert.mission_info.rewards
        translate_reward(&mut alert.mission_info.mission_reward, deps)?;
    }

    // ActiveMissions
    for mission in raw.active_missions.iter_mut() {
        // mission.node
        if let Some(region) = deps.get_region(&mission.node) {
            mission.node = region.with_plant(deps);
        };

        // mission.mission_type
        mission.mission_type = deps.get_mission_type_by_tag(&mission.mission_type);
    }

    // void storm
    for void_storm in raw.void_storms.iter_mut() {
        // void_storm.node
        if let Some(region) = deps.get_region(&void_storm.node) {
            void_storm.node = region.with_plant(deps);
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
                mission.node = region.with_plant(deps);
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
                variant.node = region.with_plant(deps);
            };
            variant.mission_type = deps.get_mission_type_by_tag(&variant.mission_type);

            // translate modifiers
            if let Some(modifier) = deps.get_sortie_modifier(&variant.modifier_type) {
                variant.modifier_name = Some(modifier.name(deps));
                variant.modifier_description = Some(modifier.description(deps));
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
            trader.node = region.with_plant(deps);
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
            trader.node = region.with_plant(deps);
        };

        for item in trader.manifest.iter_mut() {
            item.item_name = Some(deps.find_game_item(&item.item_type));
        }

        for item in trader.evergreen_manifest.iter_mut() {
            item.item_name = Some(deps.find_game_item(&item.item_type));
        }
    }

    // night wave
    for challenge in raw.season_info.active_challenges.iter_mut() {
        let c = deps.get_nightwave_challenge(&challenge.challenge);
        if let Some(c) = c {
            challenge.name = Some(c.name.clone());
            challenge.description = Some(c.description.replace("|COUNT|", &c.required.to_string()));
            challenge.xp = Some(c.standing);
        }
    }

    // invasions
    for invasion in raw.invasions.iter_mut() {
        // invasion.node
        if let Some(region) = deps.get_region(&invasion.node) {
            invasion.node = region.with_plant(deps);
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
                    name: deps.get_language(&pair.name),
                    desc: deps.get_language(&pair.description),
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
                            d.deviation = deps.get_language(&pair.name);
                            d.deviation_desc = Some(deps.get_language(&pair.description));
                        } else {
                            warn!("unknown conquest deviation: {}", d.deviation);
                        }
                    }
                    "CT_HEX" => {
                        if let Some(pair) = deps.conquests.deviations.hex.get(&d.deviation) {
                            // *var = pair.clone();
                            d.deviation = deps.get_language(&pair.name);
                            d.deviation_desc = Some(deps.get_language(&pair.description));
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
                            name: deps.get_language(&pair.name),
                            desc: deps.get_language(&pair.description),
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
                        title: deps.get_language(HexCalendar::BIRTHDAY_TITLE),
                        desc: deps.embed_args(
                            &deps.get_language(HexCalendar::BIRTHDAY_DESC),
                            &HashMap::from([(
                                HexCalendar::BIRTHDAY_VAR_NAME.to_owned(),
                                name.to_owned(),
                            )]),
                        ),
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
                    } => {
                        if let Some(c) = deps.hex_calender.challenges.get(challenge) {
                            *title = Some(deps.get_language(&c.name));
                            let temp = deps.get_language(&c.description);
                            *desc = Some(deps.embed_args(&temp, &c.vars));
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
                    } => {
                        if let Some(u) = deps.hex_calender.upgrades.get(upgrade) {
                            *name = Some(deps.get_language(&u.name));
                            let temp = deps.get_language(&u.description);
                            *desc = Some(deps.embed_args(&temp, &u.vars));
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

    let activation = t - Duration::seconds(s_over as i64);

    let expiry = activation + Days::new(7);

    let evergreen = deps.steel_path.evergreen.clone();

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
    pub name: String,
    pub description: Option<String>,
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
    pub name: String,
    pub description: String,
    #[serde(
        default = "Default::default",
        skip_serializing_if = "HashMap::is_empty"
    )]
    pub vars: HashMap<String, String>,
}

impl SortieModifier {
    pub fn name(&self, deps: &Deps) -> String {
        let name = deps.get_language(&self.name);
        deps.embed_args(&name, &self.vars)
    }

    pub fn description(&self, deps: &Deps) -> String {
        let template = deps.get_language(&self.description);
        deps.embed_args(&template, &self.vars)
    }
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

/// Load the canonical WeGame Chinese table (`data/lang.cn_zh.json`).
///
/// Falls back to the historical `data/lang.json`, so an existing deployment
/// keeps its table until the next sync rewrites it under the new name.
fn load_languages<P: AsRef<Path>>(dir: P) -> BizResult<IndexMap<String, String>> {
    let dir = dir.as_ref();
    let current = dir.join(GameLang::CnZh.table_file_name());
    let path = if fs::exists(&current)? {
        current
    } else {
        let legacy = dir.join(LEGACY_LANG_FILE);
        if fs::exists(&legacy)? {
            info!("using the legacy {LEGACY_LANG_FILE} for the CN language table");
        }
        legacy
    };

    if fs::exists(&path)? {
        let mut file = File::open(path)?;
        let mut reader = BufReader::new(&mut file);
        let res: IndexMap<String, String> = serde_json::from_reader(&mut reader)?;
        Ok(res)
    } else {
        info!(
            "no {} found, using default",
            GameLang::CnZh.table_file_name()
        );
        Ok(IndexMap::new())
    }
}

/// Load the persisted table of a single game language, if it has been generated.
fn load_lang_file<P: AsRef<Path>>(
    dir: P,
    lang: GameLang,
) -> BizResult<Option<IndexMap<String, String>>> {
    let file = dir.as_ref().join(lang.table_file_name());
    if !fs::exists(&file)? {
        return Ok(None);
    }
    let mut file = File::open(file)?;
    let mut reader = BufReader::new(&mut file);
    let res: IndexMap<String, String> = serde_json::from_reader(&mut reader)?;
    if res.is_empty() {
        return Ok(None);
    }
    Ok(Some(res))
}

/// Load every non-canonical game language table present in the deps data
/// directory (the canonical WeGame Chinese one is `deps.languages`).
fn load_game_langs<P: AsRef<Path>>(dir: P) -> BizResult<HashMap<GameLang, IndexMap<String, String>>> {
    let mut res = HashMap::new();
    for lang in GameLang::ALL {
        if lang == GameLang::CnZh {
            continue;
        }
        match load_lang_file(&dir, lang) {
            Ok(Some(table)) => {
                info!("loaded {} language entries for {}", table.len(), lang.id());
                res.insert(lang, table);
            }
            Ok(None) => info!("no {} language table yet", lang.id()),
            Err(err) => warn!("failed to load {} language table: {err}", lang.id()),
        }
    }
    Ok(res)
}

/// Language table used for the wire cross-reference: the international
/// (Steam / DE) Chinese table, which lines up with the international public
/// export (unlike the CN/wegame game language).
///
/// Returns `None` on failure; the wire generation then falls back to the loaded
/// `data/lang.cn_zh.json`.
async fn fetch_wire_lang(client: &Client, cache_dir: &Path) -> Option<IndexMap<String, String>> {
    // share the cache with the international Chinese game language table, so a
    // later `generate_language(IntlZh)` does not download it a second time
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

/// Persist the canonical WeGame Chinese table into the deps data directory
/// (`data/lang.cn_zh.json`).
pub fn save_langs<P: AsRef<Path>>(dir: P, langs: &IndexMap<String, String>) -> BizResult<()> {
    save_langs_for(dir, GameLang::CnZh, langs)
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

        let languages = load_languages(data_dir)?;
        let loaded_game_langs = load_game_langs(data_dir)?;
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
        // the international Chinese language table (not the CN/wegame one).
        let wire_lang = fetch_wire_lang(client, cache_dir).await;

        let pe = PE::new(client, cache_dir, dir.join("wire.json"), &languages)
            .with_wire_refresh(true)
            .with_wire_lang(wire_lang.as_ref());
        let (pe_data, pe_index) = pe.fetch_transform_all().await?;

        let nightwave_challenges = build_nw_challenges(&pe_data)?;

        let lang_index = match LangIndex::ensure(
            cache_dir.join("search"),
            languages.iter().map(|(k, v)| (k.as_str(), v.as_str())),
        ) {
            Ok(index) => Some(index),
            Err(err) => {
                warn!("failed to build language search index: {err}");
                None
            }
        };

        {
            let mut deps = self.deps.write().await;

            // A language table may have been generated from its CDN while this
            // (slow) export load was running. The copy read from disk wins,
            // because generating persists what it fetched, but a table that
            // only exists in memory must survive this wholesale replacement.
            let mut game_langs = loaded_game_langs;
            for (lang, table) in std::mem::take(&mut deps.game_langs) {
                game_langs.entry(lang).or_insert(table);
            }

            *deps = Deps {
                regions,
                mission_types,
                factions,
                languages,
                game_langs,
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
                lang_index,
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

    /// Replace the whole canonical language table: rebuild the search index,
    /// swap it into memory and persist it to `data/lang.cn_zh.json`.
    ///
    /// Returns early when the new table is identical to the current one.
    pub async fn replace_languages(&self, langs: IndexMap<String, String>) -> BizResult<()> {
        {
            let deps = self.deps.read().await;
            if deps.languages == langs {
                return Ok(());
            }
        }

        // Rebuild the search index before taking the lock so readers keep using
        // the previous index until the swap.
        let lang_index = match LangIndex::build(
            self.cache_dir.join("search"),
            langs.iter().map(|(k, v)| (k.as_str(), v.as_str())),
        ) {
            Ok(index) => Some(index),
            Err(err) => {
                warn!("failed to rebuild language search index: {err}");
                None
            }
        };

        let mut deps = self.deps.write().await;
        deps.languages = langs;
        deps.lang_index = lang_index;
        save_langs(&self.data_dir, &deps.languages)?;
        Ok(())
    }

    /// Fetch the in-game language table of `lang` from its game CDN, swap it in
    /// and persist it to `data/lang.<id>.json`.
    ///
    /// This is the on-demand counterpart of the periodic `LangSyncJob`, exposed
    /// to administrators through the deps API. Returns the number of entries.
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

        if lang == GameLang::CnZh {
            // the canonical table also rebuilds the search index and writes
            // `data/lang.cn_zh.json`
            self.replace_languages(langs).await?;
        } else {
            save_langs_for(&self.data_dir, lang, &langs)?;
            let mut deps = self.deps.write().await;
            deps.game_langs.insert(lang, langs);
        }

        info!("generated {count} {} language entries", lang.id());
        Ok(count)
    }

    /// Fetch every supported game language table.
    ///
    /// The fetches run concurrently so the whole sync fits inside the job
    /// timeout, and a per-language failure is logged instead of aborting the
    /// languages that did succeed.
    pub async fn generate_all_languages(&self) -> BizResult<Vec<(GameLang, usize)>> {
        let futs = GameLang::ALL.into_iter().map(|lang| async move {
            (lang, self.generate_language(lang).await)
        });
        let results = futures_util::future::join_all(futs).await;

        let mut ok = Vec::new();
        for (lang, res) in results {
            match res {
                Ok(count) => ok.push((lang, count)),
                Err(err) => warn!("failed to sync {} language table: {err}", lang.id()),
            }
        }
        Ok(ok)
    }

    /// Fetch the canonical WeGame Chinese table from the CN CDN and swap it in,
    /// persisting it to `data/lang.cn_zh.json`.
    pub async fn generate_languages(&self) -> BizResult<usize> {
        self.generate_language(GameLang::CnZh).await
    }
}

#[derive(Debug, Default)]
pub struct Deps {
    /// Mission types
    mission_types: MissionTypes,

    /// Factions
    factions: HashMap<String, FactionInfo>,

    /// Languages exported from game assets
    pub(super) languages: IndexMap<String, String>,

    /// Game language tables other than the canonical WeGame Chinese one
    /// (`languages`), keyed by [`GameLang`]. Only languages that have been
    /// fetched at least once are present.
    pub(super) game_langs: HashMap<GameLang, IndexMap<String, String>>,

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

    /// full-text search index over `languages`
    pub(super) lang_index: Option<LangIndex>,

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

    /// The language table of `lang`, when it has been fetched.
    ///
    /// The canonical WeGame Chinese table is always available; the others are
    /// `None` until they have been generated from their game CDN.
    pub fn languages_for(&self, lang: GameLang) -> Option<&IndexMap<String, String>> {
        match lang {
            GameLang::CnZh => Some(&self.languages),
            other => self.game_langs.get(&other),
        }
    }

    /// Get a language translation, return the key if no translation is found
    pub fn get_language(&self, key: &str) -> String {
        self.languages.get(key).cloned().unwrap_or_else(|| {
            warn!("no translation for {}", key);
            key.to_owned()
        })
    }

    pub fn get_nightwave_challenge(&self, key: &str) -> Option<&NWChallenge> {
        self.nightwave_challenges.get(key)
    }

    pub fn get_mission_type_by_tag(&self, key: &str) -> String {
        if let Some(mt) = self.mission_types.by_tag(key)
            && let Some(name) = mt.name.as_ref()
        {
            self.get_language(name)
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
            self.get_language(name)
        } else {
            "Unknown".to_owned()
        }
    }

    pub fn get_faction(&self, key: &str) -> String {
        if let Some(f) = self.factions.get(key) {
            f.name.clone()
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
            boss.name.clone()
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
            name: b.name.clone().map(|n| self.get_language(&n)),
            description: b.description.clone().map(|d| self.get_language(&d)),
        })
    }

    pub fn embed_args(&self, template: &str, vars: &HashMap<String, String>) -> String {
        let mut res = template.to_string();
        for (k, v) in vars.iter() {
            // a value starts with /Lotus means it's a language key
            // so we should get it from game's language resources first
            // otherwise we just use the value as is
            let v = if v.starts_with("/Lotus") {
                self.get_language(v)
            } else {
                v.clone()
            };

            res = template.replace(&format!("|{k}|"), &v);
        }
        res
    }

    /// Find a game item name by unique name
    pub fn find_game_item(&self, unique_name: &str) -> String {
        let unique_name = if unique_name.starts_with("/Lotus/StoreItems") {
            unique_name.replace("/Lotus/StoreItems", "/Lotus")
        } else {
            unique_name.to_owned()
        };

        if let Some(f) = self.flavour_ex.get(&unique_name) {
            return self.get_language(&f.name);
        }

        if let Some(o) = self.others.get(&unique_name) {
            return o.name.clone();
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
            let s = get_str(item, "name").unwrap();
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
            return (self.get_language(&f.name), 1);
        }

        if let Some(o) = self.others.get(&unique_name) {
            return (o.name.clone(), 1);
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
    name: String,
    count: u32,
    cost: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    weekly_limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct FactionInfo {
    /// 派系内部唯一标识
    key: String,
    /// 派系名称
    name: String,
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
    pub fn with_plant(&self, deps: &Deps) -> String {
        format!(
            "{}({})",
            deps.get_language(&self.name),
            deps.get_language(&self.system_name)
        )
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
        let result = fill_raw_world_state(&mut raw, &deps).await?;
        dbg!(&result);
        // assert!(result.is_ok());
        Ok(())
    }
}
