//! Weapon icon assets for scoreboard weapon matching: the flat weapon images of the community
//! data-mining repository Leanny/splat3, mapped to stat.ink keys through the SplatNet weapon id in
//! `WeaponInfoMain.json` (stat.ink lists that id among a weapon's aliases). Fetched once into
//! `<data>/assets`.

use std::path::PathBuf;

use anyhow::{anyhow, Result};
use serde_json::Value;

use crate::config::{data_dir, USER_AGENT};

const LEANNY_API: &str = "https://api.github.com/repos/Leanny/splat3/contents";
const LEANNY_RAW: &str = "https://raw.githubusercontent.com/Leanny/splat3/main";

pub fn assets_dir() -> PathBuf {
    data_dir().join("assets")
}

fn client() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder().user_agent(USER_AGENT).timeout(std::time::Duration::from_secs(120)).build()?)
}

/// `latest` may be a symlink entry that raw.githubusercontent does not serve; fall back to the newest
/// numbered data directory.
fn weapon_info_url(c: &reqwest::blocking::Client) -> Result<String> {
    let url = format!("{LEANNY_RAW}/data/mush/latest/WeaponInfoMain.json");
    if let Ok(r) = c.get(&url).send() {
        if r.status().is_success() {
            if let Ok(t) = r.text() {
                if t.trim_start().starts_with('[') {
                    return Ok(url);
                }
            }
        }
    }
    let listing: Value = c.get(format!("{LEANNY_API}/data/mush")).send()?.error_for_status()?.json()?;
    let mut versions: Vec<u64> = listing.as_array().into_iter().flatten().filter_map(|e| e["name"].as_str()?.parse().ok()).collect();
    versions.sort_unstable();
    let v = versions.last().ok_or_else(|| anyhow!("could not find WeaponInfoMain.json in Leanny/splat3"))?;
    Ok(format!("{LEANNY_RAW}/data/mush/{v}/WeaponInfoMain.json"))
}

/// The icon folders of the repository that can be fetched, by the name they get under
/// `<data>/assets`: flat weapon images (the scoreboard's weapons), gear abilities (the map, the
/// death screen and the player's gear screens show them) and sub/special weapons (the map).
pub const ICON_DIRS: [&str; 3] = ["weapon_flat", "skill", "subspe"];

/// Download `WeaponInfoMain.json` and every icon folder (`ICON_DIRS`), or only the folders in
/// `only` (then `WeaponInfoMain.json` is left as it is). Files already present with the listed size
/// are skipped.
pub fn fetch_assets(only: Option<&[String]>, progress: &mut dyn FnMut(&str)) -> Result<PathBuf> {
    let d = assets_dir();
    std::fs::create_dir_all(&d)?;
    let c = client()?;
    if only.is_none() {
        let url = weapon_info_url(&c)?;
        progress(&format!("weapon info: {url}"));
        let info = c.get(&url).send()?.error_for_status()?.text()?;
        std::fs::write(d.join("WeaponInfoMain.json"), &info)?;
    }
    for dir in ICON_DIRS {
        if only.map_or(false, |o| !o.iter().any(|x| x == dir)) {
            continue;
        }
        fetch_icon_dir(&c, dir, progress)?;
    }
    progress("done");
    Ok(d)
}

fn fetch_icon_dir(c: &reqwest::blocking::Client, dir: &str, progress: &mut dyn FnMut(&str)) -> Result<()> {
    let target_dir = assets_dir().join(dir);
    std::fs::create_dir_all(&target_dir)?;
    let listing: Value = c.get(format!("{LEANNY_API}/images/{dir}")).send()?.error_for_status()?.json()?;
    let entries: Vec<&Value> = listing.as_array().into_iter().flatten().filter(|e| e["name"].as_str().map_or(false, |n| n.to_ascii_lowercase().ends_with(".png"))).collect();
    progress(&format!("{dir}: {} icons", entries.len()));
    for (i, e) in entries.iter().enumerate() {
        let name = e["name"].as_str().unwrap_or_default();
        // (a name from the listing never leaves the folder)
        if name.is_empty() || name.contains(['/', '\\']) || name.contains("..") {
            continue;
        }
        let target = target_dir.join(name);
        let size = e["size"].as_u64();
        if target.exists() && size.map_or(false, |s| std::fs::metadata(&target).map(|m| m.len() == s).unwrap_or(false)) {
            continue;
        }
        let Some(dl) = e["download_url"].as_str() else { continue };
        let bytes = c.get(dl).send()?.error_for_status()?.bytes()?;
        std::fs::write(&target, &bytes)?;
        if (i + 1) % 25 == 0 {
            progress(&format!("  {}/{}", i + 1, entries.len()));
        }
    }
    Ok(())
}
