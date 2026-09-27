//! Download and decode the in-game language table (`/Languages.bin`) from the
//! CN game CDN.
//!
//! This mirrors what the game client (and the reference `warframe-cache-tools`
//! implementation) does:
//!
//! 1. fetch the tiny meta manifest `/H.Cache.bin` (from the `origin` host with
//!    a random nonce to bust the CDN cache) and locate `/B.Cache.Windows_zh.bin`,
//! 2. fetch that Windows manifest and locate `/Languages.bin`,
//! 3. fetch `/Languages.bin` (SHCC + Oodle) and decode its `H` chunk.
//!
//! The manifest hash in the request path is the base64 (no padding, `/` -> `-`)
//! encoding of the 16-byte hash, matching `b64m_encode` in the reference.
//!
//! Both the Windows manifest hash and the downloaded `/Languages.bin` are cached
//! in `cache_dir`, so an unchanged game version is not downloaded again.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;
use std::time::Duration;

use base64::Engine;
use binrw::BinRead;
use bytes::Buf;
use bytes::Bytes;
use indexmap::IndexMap;
use reqwest::Client;

use crate::compress::oodle_decompress;
use crate::decode_languages;
use crate::error::CacheErr;
use crate::error::CacheResult;

/// Base URL of the CN game CDN.
const CDN_BASE: &str = "https://content-zhpt.wf.qq.com";

/// Meta manifest that points at the per-platform manifests.
const META_MANIFEST: &str = "/H.Cache.bin";

/// Windows manifest for the language we want.
const WINDOWS_MANIFEST: &str = "/B.Cache.Windows_zh.bin";

/// Language suffix used for the `/Languages.bin` request path.
const LANG_SUFFIX: &str = "_zh";

/// The file we actually decode.
const LANG_FILE: &str = "/Languages.bin";

/// Placeholder hash used when the (changing) meta manifest is requested.
const SENTINEL_HASH: &str = "---------------------w";

/// Resource type ids (see `get_type_id` in the reference implementation).
const TYPE_MANIFEST: &str = "E";
const TYPE_BIN: &str = "2C";

/// Maximum time for a single CDN request. Large cache files need more than the
/// short timeout of the shared client.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// Download and decode the CN language table.
///
/// Returns the decoded `key -> text` map, sorted by key. The Windows manifest
/// hash and the downloaded `/Languages.bin` are cached inside `cache_dir`.
pub async fn fetch_languages<P: AsRef<Path>>(
    client: &Client,
    cache_dir: P,
) -> CacheResult<IndexMap<String, String>> {
    let cache_dir = cache_dir.as_ref();
    std::fs::create_dir_all(cache_dir)?;

    let win_hash_file = cache_dir.join("windows.hash");
    let lang_file = cache_dir.join("Languages.bin_zh");

    // 1. meta manifest (tiny, always fetched via origin to avoid a stale CDN copy)
    let nonce = rand::random::<u32>();
    let meta_url =
        format!("{CDN_BASE}/origin/{nonce:08X}/0{META_MANIFEST}!{TYPE_MANIFEST}_{SENTINEL_HASH}");

    let meta = parse_manifest(&decode_shcc(&download(client, &meta_url).await?)?)?;
    let win_hash = *meta
        .get(WINDOWS_MANIFEST)
        .ok_or_else(|| CacheErr::InvalidIndex(WINDOWS_MANIFEST.to_owned()))?;

    // 2. reuse the cached Languages.bin when the Windows manifest is unchanged
    if lang_file.exists() {
        if let Ok(cached) = std::fs::read(&win_hash_file) {
            if cached.as_slice() == win_hash.as_slice() {
                return decode_lang_file(&lang_file);
            }
        }
    }

    // 3. Windows manifest -> `/Languages.bin` hash
    let win_url = format!(
        "{CDN_BASE}/0{WINDOWS_MANIFEST}!{TYPE_MANIFEST}_{}",
        b64m_encode(&win_hash)
    );
    let win = parse_manifest(&decode_shcc(&download(client, &win_url).await?)?)?;
    let lang_hash = *win
        .get(LANG_FILE)
        .ok_or_else(|| CacheErr::InvalidIndex(LANG_FILE.to_owned()))?;

    // 4. Languages.bin
    let lang_url = format!(
        "{CDN_BASE}/0{LANG_SUFFIX}{LANG_FILE}!{TYPE_BIN}_{}",
        b64m_encode(&lang_hash)
    );
    let lang_raw = download(client, &lang_url).await?;

    std::fs::write(&win_hash_file, win_hash)?;
    std::fs::write(&lang_file, &lang_raw)?;

    decode_shcc_langs(&lang_raw)
}

async fn download(client: &Client, url: &str) -> CacheResult<Vec<u8>> {
    let resp = client.get(url).timeout(REQUEST_TIMEOUT).send().await?;
    if !resp.status().is_success() {
        return Err(CacheErr::HttpStatus(resp.status().as_u16()));
    }
    Ok(resp.bytes().await?.to_vec())
}

/// base64 (no padding) with `/` replaced by `-`, matching `b64m_encode`.
fn b64m_encode(hash: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD_NO_PAD
        .encode(hash)
        .replace('/', "-")
}

/// Decode the `H` chunk of an SHCC file.
///
/// A file usually starts with the `SHCC` magic; when it doesn't, the whole file
/// is a single Oodle stream (an unknown length, estimated like the reference).
fn decode_shcc(raw: &[u8]) -> CacheResult<Vec<u8>> {
    let owned;
    let data = if raw.starts_with(b"SHCC") {
        raw
    } else {
        owned = oodle_decompress(raw, raw.len() * 10);
        owned.as_slice()
    };

    let shcc = SHCC::read_le(&mut Cursor::new(data))?;
    decode_chunk(&shcc.h)
}

fn decode_shcc_langs(raw: &[u8]) -> CacheResult<IndexMap<String, String>> {
    let h = decode_shcc(raw)?;
    let mut langs = decode_languages(&mut Cursor::new(h))?;
    langs.sort_keys();
    Ok(langs)
}

fn decode_lang_file(path: &Path) -> CacheResult<IndexMap<String, String>> {
    decode_shcc_langs(&std::fs::read(path)?)
}

/// Decode one SHCC chunk: uncompressed (`typ == 0`) or a sequence of Oodle
/// blocks (`typ == 2`).
fn decode_chunk(chunk: &SHCCChunk) -> CacheResult<Vec<u8>> {
    let total = chunk.decompressed_size as usize;
    if chunk.typ == 0 {
        return Ok(chunk.data.clone());
    }
    if chunk.typ != 2 {
        return Err(CacheErr::InvalidShcc);
    }

    let data = &chunk.data;
    let mut out = Vec::with_capacity(total);
    let mut i = 0_usize;
    while out.len() < total {
        let head = data.get(i..i + 8).ok_or(CacheErr::InvalidShcc)?;
        let num1 = u32::from_be_bytes(head[0..4].try_into().unwrap());
        let num2 = u32::from_be_bytes(head[4..8].try_into().unwrap());
        i += 8;

        let block_compressed = ((num1 >> 2) & 0xFF_FF_FF) as usize;
        let block_decompressed = ((num2 >> 5) & 0xFF_FF_FF) as usize;

        let block = data
            .get(i..i + block_compressed)
            .ok_or(CacheErr::InvalidShcc)?;
        i += block_compressed;

        out.extend_from_slice(&oodle_decompress(block, block_decompressed));
    }
    Ok(out)
}

/// Parse an SHCC manifest: a 20 byte header followed by batches of
/// `count` entries, each `u32 path_len`, `path`, 16-byte hash, 4 unknown bytes.
///
/// Leading zero counts are skipped, matching the reference implementation.
fn parse_manifest(h: &[u8]) -> CacheResult<HashMap<String, [u8; 16]>> {
    if h.len() < 20 {
        return Err(CacheErr::InvalidShcc);
    }

    let mut r = Bytes::copy_from_slice(h);
    r.advance(20);

    let mut map = HashMap::new();
    let mut remaining = 0_u32;
    while r.remaining() >= 4 {
        while remaining == 0 {
            if r.remaining() < 4 {
                return Ok(map);
            }
            remaining = r.get_u32_le();
        }
        remaining -= 1;

        if r.remaining() < 4 {
            return Err(CacheErr::InvalidShcc);
        }
        let len = r.get_u32_le() as usize;
        if r.remaining() < len + 16 + 4 {
            return Err(CacheErr::InvalidShcc);
        }

        let name = String::from_utf8_lossy(r.copy_to_bytes(len).as_ref()).into_owned();
        let mut hash = [0_u8; 16];
        hash.copy_from_slice(r.copy_to_bytes(16).as_ref());
        r.advance(4);

        map.insert(name, hash);
    }
    Ok(map)
}

#[allow(dead_code)]
#[binrw::binrw]
#[derive(Debug)]
#[br(magic = b"SHCC")]
struct SHCC {
    /// version marker (`0x1f`)
    num: u32,

    h: SHCCChunk,
}

#[binrw::binrw]
#[br(little)]
#[derive(Debug)]
struct SHCCChunk {
    typ: u8,

    decompressed_size: u32,

    compressed_size: u32,
    #[br(count = compressed_size)]
    data: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "network + needs the Oodle native library"]
    async fn test_manifest_chain() -> eyre::Result<()> {
        let client = Client::new();
        let cache_dir = std::path::PathBuf::from("../cache/temp/lang");
        let langs = fetch_languages(&client, &cache_dir).await?;
        println!("decoded {} language entries", langs.len());
        assert!(!langs.is_empty());
        Ok(())
    }

    #[test]
    #[ignore = "needs a previously downloaded ../cache/temp/h.cache.bin"]
    fn test_parse_meta_manifest() -> eyre::Result<()> {
        let raw = std::fs::read("../cache/temp/h.cache.bin")?;
        let h = decode_shcc(&raw)?;
        let manifest = parse_manifest(&h)?;
        for (path, hash) in &manifest {
            println!("{path} {}", b64m_encode(hash));
        }
        Ok(())
    }
}
