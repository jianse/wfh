//! Regenerate `data/wire.json` and the pending list from the public export
//! files that are already cached on disk.
//!
//! The service does the same thing while it loads its dependencies
//! (`POST /v1/authed/raw_world_state/deps/reload`), but this binary needs neither
//! network nor database, which is what makes it convenient for a data refresh
//! and for reproducing a wire table.
//!
//! ```text
//! cargo run -p export --bin gen-wire --features bin -- \
//!     --cache ../cache --data ../data --wire ../data/wire.json
//! ```

use std::collections::HashMap;
use std::path::PathBuf;

use clap::Parser;
use export::PublicExports;
use export::load_pending_file;
use export::load_wire_file;
use export::refresh_wire_file_for;
use export::save_all;
use export::write_pending_file;
use indexmap::IndexMap;

#[derive(Debug, Parser)]
#[command(about = "Regenerate data/wire.json from the cached public export")]
struct Opts {
    /// Directory holding the downloaded `Export*_zh.json!...` files
    #[arg(long, default_value = "../cache")]
    cache: PathBuf,

    /// Directory holding the game language tables (`lang.<id>.json`)
    #[arg(long, default_value = "../data")]
    data: PathBuf,

    /// The wire file to (re)write
    #[arg(long, default_value = "../data/wire.json")]
    wire: PathBuf,

    /// The language the public export is cross-referenced against
    #[arg(long, default_value = "intl_zh")]
    lang: String,

    /// The other game language tables, used to reject a template a client could
    /// not resolve. Defaults to `intl_en`.
    #[arg(long, value_delimiter = ',', default_values_t = [String::from("intl_en")])]
    other_langs: Vec<String>,

    /// Also write the transformed export (`Export{cat}.json`) to this directory
    #[arg(long)]
    out: Option<PathBuf>,
}

fn read_table(data: &PathBuf, id: &str) -> eyre::Result<IndexMap<String, String>> {
    let path = data.join(format!("lang.{id}.json"));
    let table: IndexMap<String, String> = serde_json::from_slice(&std::fs::read(&path)?)?;
    Ok(table)
}

fn load_cached_export(cache: &PathBuf) -> eyre::Result<PublicExports> {
    let mut pe: PublicExports = HashMap::new();
    for entry in std::fs::read_dir(cache)? {
        let path = entry?.path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let Some((file, _)) = name.split_once('!') else {
            continue;
        };
        let Some(cat) = file.strip_prefix("Export").and_then(|name| {
            name.strip_suffix("_zh.json")
                .or_else(|| name.strip_suffix(".json"))
        }) else {
            continue;
        };
        // several cached versions may exist; the last one read wins
        let value: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        pe.insert(cat.to_owned(), value);
    }
    Ok(pe)
}

fn main() -> eyre::Result<()> {
    let opts = Opts::parse();

    let lang = read_table(&opts.data, &opts.lang)?;
    let others: Vec<IndexMap<String, String>> = opts
        .other_langs
        .iter()
        .filter_map(|id| read_table(&opts.data, id).ok())
        .collect();
    let other_refs: Vec<&IndexMap<String, String>> = others.iter().collect();

    let pe = load_cached_export(&opts.cache)?;
    println!("loaded {} export categories", pe.len());
    eyre::ensure!(!pe.is_empty(), "no cached export found in {:?}", opts.cache);

    let generated = refresh_wire_file_for(&pe, &lang, &opts.lang, &other_refs, &opts.wire)?;
    let wire = load_wire_file(&opts.wire)?;
    println!(
        "wrote {}: {} fields, {} pending, cross-referenced with {}",
        opts.wire.display(),
        wire.fields.len(),
        generated.pending.len(),
        opts.lang,
    );

    if let Some(out) = &opts.out {
        let lang_map: HashMap<String, String> = lang
            .iter()
            .map(|(key, text)| (key.clone(), text.clone()))
            .collect();
        let replacer = export::PeReplacer::new()
            .with_wire_map(wire.fields.clone())
            .with_lang(lang_map);
        let mut pe = pe;
        let (reverse_map, not_found) = export::export_to_neutral(&mut pe, &replacer)?;
        save_all(&pe, out)?;

        // merge the transform's own pending entries into the wire pending list
        let pending_path = opts.wire.with_file_name(export::PENDING_FILE);
        let mut pending = load_pending_file(&pending_path).unwrap_or_default();
        pending.extend(not_found.into_pending_entries());
        let mut seen = std::collections::HashSet::new();
        pending.retain(|entry| seen.insert((entry.unique_name.clone(), entry.prop.clone())));
        write_pending_file(&pending_path, &pending)?;

        println!(
            "wrote {} transformed categories to {} ({} reverse entries, {} unresolved)",
            pe.len(),
            out.display(),
            reverse_map.len(),
            pending.len()
        );
    }

    Ok(())
}
