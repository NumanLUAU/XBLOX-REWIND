/* written by: @corescripts */

//! Standalone mode: PC games next to the Roblox ones. Finds Steam and Epic installs, adds games
//! you type in yourself, keeps favorites on disk, and pulls icons / descriptions / achievements
//! from Steam. Every game gets a fake universe id above `PC_BASE` so the normal tiles, detail
//! screen and search can carry it without knowing the difference.

use crate::api::{GameDetails, GameInfo};
use crate::assets::fnv;
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

// >> ids

pub const PC_BASE: u64 = 1 << 60;

/// 0 = Off, 1 = Mixed (PC next to Roblox), 2 = On (standalone, PC only)
static MODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Configure > PC Games: "On" (standalone), "Mixed" or "Off"
pub fn set_mode(name: &str) {
    let m = match name {
        "On" => 2,
        "Mixed" => 1,
        _ => 0,
    };
    MODE.store(m, std::sync::atomic::Ordering::Relaxed);
}

pub fn enabled() -> bool {
    MODE.load(std::sync::atomic::Ordering::Relaxed) != 0
}

/// Standalone: no Roblox at all
pub fn only() -> bool {
    MODE.load(std::sync::atomic::Ordering::Relaxed) == 2
}

pub fn is_pc(id: u64) -> bool {
    id & PC_BASE != 0 && id < (1 << 62)
}

fn id_for(key: &str) -> u64 {
    PC_BASE | (fnv(key.as_bytes()) & 0x0FFF_FFFF_FFFF_FFFF)
}

// >> model

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PcGame {
    pub key: String,
    pub name: String,
    pub creator: String,
    pub description: String,
    /// https URL or file:// path; empty means "find one"
    pub icon: String,
    pub screenshots: Vec<String>,
    /// what to run: a steam:// / com.epicgames.launcher:// URI, or an exe path
    pub launch: String,
    pub source: String,
    pub steam_app_id: u64,
    pub install_dir: String,
    /// unix time of the last update (Steam manifest, Epic manifest or the exe's mtime)
    #[serde(default)]
    pub updated: u64,
    #[serde(skip)]
    pub hidden: bool,
}

impl PcGame {
    pub fn universe(&self) -> u64 {
        id_for(&self.key)
    }

    fn info(&self) -> GameInfo {
        GameInfo { universe_id: self.universe(), place_id: self.universe(), name: self.name.clone(), ..Default::default() }
    }

    pub fn is_custom(&self) -> bool {
        self.key.starts_with("custom:")
    }
}

/// Edits to a game the launcher found itself (Steam / Epic): empty fields keep the original.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Override {
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub creator: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub icon: String,
}

fn data_dir() -> PathBuf {
    let d = dirs::data_local_dir().unwrap_or_default().join("XboxShell");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Everything fetched from the web lives here so the library works offline.
fn cache_dir(sub: &str) -> PathBuf {
    let d = data_dir().join("pc_cache").join(sub);
    let _ = std::fs::create_dir_all(&d);
    d
}

static LIBRARY: OnceLock<Mutex<Vec<PcGame>>> = OnceLock::new();
static STEAM_CACHE: OnceLock<Mutex<HashMap<u64, Value>>> = OnceLock::new();

fn overrides_path() -> PathBuf {
    data_dir().join("pc_overrides.json")
}

fn load_overrides() -> HashMap<String, Override> {
    std::fs::read_to_string(overrides_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_overrides(m: &HashMap<String, Override>) {
    if let Ok(t) = serde_json::to_string_pretty(m) {
        let _ = std::fs::write(overrides_path(), t);
    }
}

fn scan() -> Vec<PcGame> {
    let mut all = steam_games();
    all.extend(epic_games());
    all.extend(custom_games());
    let ov = load_overrides();
    for g in all.iter_mut() {
        if let Some(o) = ov.get(&g.key) {
            g.hidden = o.hidden;
            if !o.name.is_empty() {
                g.name = o.name.clone();
            }
            if !o.creator.is_empty() {
                g.creator = o.creator.clone();
            }
            if !o.description.is_empty() {
                g.description = o.description.clone();
            }
            if !o.icon.is_empty() {
                g.icon = o.icon.clone();
            }
        }
    }
    all.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    all.dedup_by(|a, b| a.key == b.key);
    all
}

fn library() -> &'static Mutex<Vec<PcGame>> {
    LIBRARY.get_or_init(|| Mutex::new(scan()))
}

pub fn rescan() {
    if let Some(l) = LIBRARY.get() {
        *l.lock().unwrap() = scan();
    }
}

fn find(universe: u64) -> Option<PcGame> {
    library().lock().ok()?.iter().find(|g| g.universe() == universe).cloned()
}

fn visible() -> Vec<PcGame> {
    library().lock().map(|l| l.iter().filter(|g| !g.hidden).cloned().collect()).unwrap_or_default()
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn mtime(p: &Path) -> u64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)
}

/// "Dec 14, 2026" from a unix time.
pub fn fmt_date(unix: u64) -> String {
    if unix == 0 {
        return "Unknown".into();
    }
    let z = (unix / 86400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    const NAMES: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{} {}, {}", NAMES[(m - 1) as usize], d, y)
}

// >> steam

fn steam_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if let Ok(o) = std::process::Command::new("reg").args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"]).creation_flags(0x0800_0000).output() {
            let text = String::from_utf8_lossy(&o.stdout).to_string();
            if let Some(line) = text.lines().find(|l| l.contains("SteamPath")) {
                if let Some(p) = line.split("REG_SZ").nth(1) {
                    let p = PathBuf::from(p.trim());
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }
    ["C:/Program Files (x86)/Steam", "C:/Program Files/Steam"].iter().map(PathBuf::from).find(|p| p.exists())
}

/// Every `"key"  "value"` pair on one line.
fn vdf_pair(line: &str) -> Option<(String, String)> {
    let mut parts = line.split('"').filter(|s| !s.trim().is_empty());
    let k = parts.next()?.to_string();
    let v = parts.next()?.to_string();
    Some((k, v))
}

fn steam_libraries(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![root.to_path_buf()];
    if let Ok(t) = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
        for line in t.lines() {
            if let Some((k, v)) = vdf_pair(line) {
                if k == "path" {
                    let p = PathBuf::from(v.replace("\\\\", "/"));
                    let known = out.iter().any(|o| o.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy()));
                    if p.exists() && !known {
                        out.push(p);
                    }
                }
            }
        }
    }
    out
}

fn steam_games() -> Vec<PcGame> {
    let Some(root) = steam_root() else { return Vec::new() };
    let mut out = Vec::new();
    for lib in steam_libraries(&root) {
        let Ok(rd) = std::fs::read_dir(lib.join("steamapps")) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
                continue;
            }
            let Ok(t) = std::fs::read_to_string(e.path()) else { continue };
            let (mut appid, mut title, mut dir, mut updated) = (0u64, String::new(), String::new(), 0u64);
            for line in t.lines() {
                match vdf_pair(line) {
                    Some((k, v)) if k == "appid" => appid = v.parse().unwrap_or(0),
                    Some((k, v)) if k == "name" => title = v,
                    Some((k, v)) if k == "installdir" => dir = v,
                    Some((k, v)) if k == "LastUpdated" => updated = v.parse().unwrap_or(0),
                    _ => {}
                }
            }
            // runtimes and redistributables are not games
            let skip = ["Steamworks Common Redistributables", "Steam Linux Runtime", "Proton", "Steam Controller Configs"];
            if appid == 0 || title.is_empty() || skip.iter().any(|s| title.starts_with(s)) {
                continue;
            }
            out.push(PcGame {
                key: format!("steam:{appid}"),
                name: title,
                creator: String::new(),
                launch: format!("steam://rungameid/{appid}"),
                source: "Steam".into(),
                steam_app_id: appid,
                install_dir: lib.join("steamapps/common").join(dir).to_string_lossy().into_owned(),
                updated,
                ..Default::default()
            });
        }
    }
    out
}

/// The signed-in Steam account: (SteamID64, persona name). Only those two fields are read.
pub fn steam_account() -> Option<(String, String)> {
    let root = steam_root()?;
    let t = std::fs::read_to_string(root.join("config/loginusers.vdf")).ok()?;
    let (mut id, mut name) = (String::new(), String::new());
    let mut best: Option<(String, String)> = None;
    let mut last: Option<(String, String)> = None;
    for line in t.lines() {
        match vdf_pair(line) {
            Some((k, v)) if k == "PersonaName" => {
                name = v;
                last = Some((id.clone(), name.clone()));
            }
            Some((k, v)) if k == "MostRecent" && v == "1" => best = Some((id.clone(), name.clone())),
            Some(_) => {}
            None => {
                // a block header: the bare "7656..." line
                if let Some(q) = line.trim().strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
                    if q.len() == 17 && q.chars().all(|c| c.is_ascii_digit()) {
                        id = q.to_string();
                    }
                }
            }
        }
    }
    // newer Steam builds no longer write MostRecent: fall back to the last account listed
    best.or(last)
}

/// Store page JSON for an app, kept on disk for two weeks (and for good when offline).
fn steam_store(appid: u64) -> Option<Value> {
    let cache = STEAM_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(v) = cache.lock().ok()?.get(&appid) {
        return Some(v.clone());
    }
    let file = cache_dir("steam").join(format!("{appid}.json"));
    let old: Option<Value> = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok());
    let fresh = mtime(&file) + 14 * 86400 > unix_now();
    if let (Some(v), true) = (&old, fresh) {
        cache.lock().ok()?.insert(appid, v.clone());
        return old;
    }
    let fetched = (|| -> Option<Value> {
        let b = crate::api::get_bytes_anon(&format!("https://store.steampowered.com/api/appdetails?appids={appid}&cc=us&l=english")).ok()?;
        let v: Value = serde_json::from_slice(&b).ok()?;
        let mut d = v[appid.to_string()]["data"].clone();
        if d.is_null() {
            return None;
        }
        // thumbs up / down counts: the review histogram adds up to the all-time totals
        if let Ok(b) = crate::api::get_bytes_anon(&format!("https://store.steampowered.com/appreviewhistogram/{appid}?l=english")) {
            if let Ok(r) = serde_json::from_slice::<Value>(&b) {
                let sum = |k: &str| r["results"]["rollups"].as_array().map(|a| a.iter().filter_map(|x| x[k].as_i64()).sum::<i64>()).unwrap_or(0);
                d["xblox_reviews"] = serde_json::json!({ "total_positive": sum("recommendations_up"), "total_negative": sum("recommendations_down") });
            }
        }
        // the latest news post stands in for "last updated" when the game is not installed
        if let Ok(b) = crate::api::get_bytes_anon(&format!("https://api.steampowered.com/ISteamNews/GetNewsForApp/v2/?appid={appid}&count=1&maxlength=1")) {
            if let Ok(n) = serde_json::from_slice::<Value>(&b) {
                d["xblox_news"] = n["appnews"]["newsitems"][0]["date"].clone();
            }
        }
        let _ = std::fs::write(&file, d.to_string());
        Some(d)
    })();
    let v = fetched.or(old)?;
    cache.lock().ok()?.insert(appid, v.clone());
    Some(v)
}

/// A Steam store match for a game found elsewhere (Epic): used only for art and the description.
fn steam_lookup(name: &str) -> Option<u64> {
    let b = crate::api::get_bytes_anon(&format!("https://store.steampowered.com/api/storesearch/?term={}&cc=us&l=en", urlencoding::encode(name))).ok()?;
    let v: Value = serde_json::from_slice(&b).ok()?;
    let item = v["items"].as_array()?.iter().find(|i| i["name"].as_str().map(|n| n.eq_ignore_ascii_case(name)).unwrap_or(false))?;
    item["id"].as_u64()
}

fn xml_tag(block: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let Some(i) = block.find(&open) else { return String::new() };
    let rest = &block[i + open.len()..];
    let end = rest.find(&format!("</{tag}>")).unwrap_or(rest.len());
    rest[..end].trim().trim_start_matches("<![CDATA[").trim_end_matches("]]>").trim().to_string()
}

/// (unlocked, total, [(unlocked, name, description)]) from the public community stats page;
/// None when the profile is private.
fn steam_achievements(appid: u64) -> Option<(usize, usize, Vec<(bool, String, String)>)> {
    let (id, _) = steam_account()?;
    let b = crate::api::get_bytes_anon(&format!("https://steamcommunity.com/profiles/{id}/stats/{appid}/?xml=1")).ok()?;
    let text = String::from_utf8_lossy(&b).to_string();
    if !text.contains("<achievement") {
        return None;
    }
    let mut rows = Vec::new();
    for chunk in text.split("<achievement closed=").skip(1) {
        rows.push((chunk.starts_with("\"1\""), xml_tag(chunk, "name"), xml_tag(chunk, "description")));
    }
    let done = rows.iter().filter(|r| r.0).count();
    let total = rows.len();
    // unlocked first
    rows.sort_by_key(|r| !r.0);
    Some((done, total, rows))
}

/// Your own screenshots for a Steam game, newest first (local files).
fn steam_screenshots(appid: u64) -> Vec<String> {
    let (Some(root), Some((id64, _))) = (steam_root(), steam_account()) else { return Vec::new() };
    let Ok(n) = id64.parse::<u64>() else { return Vec::new() };
    let id3 = n - 76561197960265728;
    let dir = root.join(format!("userdata/{id3}/760/remote/{appid}/screenshots"));
    let mut files: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().extension().map(|x| x.eq_ignore_ascii_case("jpg")).unwrap_or(false))
                .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path().to_string_lossy().into_owned())))
                .collect()
        })
        .unwrap_or_default();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.into_iter().take(6).map(|f| format!("file://{}", f.1)).collect()
}

// >> epic

fn epic_games() -> Vec<PcGame> {
    let dir = Path::new("C:/ProgramData/Epic/EpicGamesLauncher/Data/Manifests");
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        if e.path().extension().map(|x| x != "item").unwrap_or(true) {
            continue;
        }
        let Ok(t) = std::fs::read_to_string(e.path()) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
        let (Some(app), Some(title)) = (v["AppName"].as_str(), v["DisplayName"].as_str()) else { continue };
        // DLC and add-ons name a different main game (a plain game leaves it empty)
        if v["MainGameAppName"].as_str().map(|m| !m.is_empty() && m != app).unwrap_or(false) {
            continue;
        }
        if v["bIsApplication"].as_bool() == Some(false) {
            continue;
        }
        let ns = v["CatalogNamespace"].as_str().unwrap_or("");
        let cat = v["CatalogItemId"].as_str().unwrap_or("");
        out.push(PcGame {
            key: format!("epic:{app}"),
            name: title.to_string(),
            launch: format!("com.epicgames.launcher://apps/{ns}%3A{cat}%3A{app}?action=launch&silent=true"),
            source: "Epic Games".into(),
            install_dir: v["InstallLocation"].as_str().unwrap_or("").to_string(),
            updated: mtime(&e.path()),
            ..Default::default()
        });
    }
    out
}

// >> custom

#[derive(Serialize, Deserialize, Default)]
struct CustomFile {
    games: Vec<PcGame>,
}

fn custom_path() -> PathBuf {
    data_dir().join("pcgames.json")
}

fn read_custom() -> CustomFile {
    std::fs::read_to_string(custom_path()).ok().and_then(|t| serde_json::from_str::<CustomFile>(&t).ok()).unwrap_or_default()
}

fn custom_games() -> Vec<PcGame> {
    read_custom()
        .games
        .into_iter()
        .map(|mut g| {
            if g.key.is_empty() {
                g.key = format!("custom:{}", g.name);
            }
            g.source = "Custom".into();
            if g.updated == 0 {
                g.updated = mtime(Path::new(&g.launch));
            }
            g
        })
        .collect()
}

// >> managing the library

/// One line of the Manage PC Games list.
#[derive(Clone, Debug)]
pub struct ManageRow {
    pub universe: u64,
    pub name: String,
    pub source: String,
    pub hidden: bool,
}

pub fn manage_rows() -> Vec<ManageRow> {
    library().lock().map(|l| l.iter().map(|g| ManageRow { universe: g.universe(), name: g.name.clone(), source: g.source.clone(), hidden: g.hidden }).collect()).unwrap_or_default()
}

/// What the edit screen shows and saves.
#[derive(Clone, Debug, Default)]
pub struct EditModel {
    pub key: String,
    pub name: String,
    pub creator: String,
    pub description: String,
    pub launch: String,
    /// "" = automatic (SteamGridDB, else the store header)
    pub icon: String,
    pub source: String,
    pub hidden: bool,
}

impl EditModel {
    pub fn is_custom(&self) -> bool {
        self.key.is_empty() || self.key.starts_with("custom:")
    }
}

pub fn edit_model(universe: u64) -> Option<EditModel> {
    let g = find(universe)?;
    Some(EditModel { key: g.key, name: g.name, creator: g.creator, description: g.description, launch: g.launch, icon: g.icon, source: g.source, hidden: g.hidden })
}

/// Saves a new custom game or the edits to an existing one; returns its universe id.
pub fn save_model(m: &EditModel) -> Result<u64> {
    if m.name.trim().is_empty() {
        return Err(anyhow!("A game needs a title"));
    }
    let key = if m.key.is_empty() { format!("custom:{}", uuid::Uuid::new_v4().simple()) } else { m.key.clone() };
    if key.starts_with("custom:") {
        let mut f = read_custom();
        f.games.retain(|g| g.key != key);
        f.games.push(PcGame {
            key: key.clone(),
            name: m.name.trim().to_string(),
            creator: m.creator.trim().to_string(),
            description: m.description.trim().to_string(),
            icon: m.icon.clone(),
            launch: m.launch.trim().to_string(),
            source: "Custom".into(),
            ..Default::default()
        });
        std::fs::write(custom_path(), serde_json::to_string_pretty(&f)?)?;
        // hiding is kept in the override file for every kind of game
        let mut ov = load_overrides();
        ov.entry(key.clone()).or_default().hidden = m.hidden;
        save_overrides(&ov);
    } else {
        let base = steam_games().into_iter().chain(epic_games()).find(|g| g.key == key);
        let mut ov = load_overrides();
        let o = ov.entry(key.clone()).or_default();
        let keep = |new: &str, old: &str| if new.trim() == old { String::new() } else { new.trim().to_string() };
        o.hidden = m.hidden;
        o.name = keep(&m.name, base.as_ref().map(|b| b.name.as_str()).unwrap_or(""));
        o.creator = keep(&m.creator, base.as_ref().map(|b| b.creator.as_str()).unwrap_or(""));
        o.description = keep(&m.description, base.as_ref().map(|b| b.description.as_str()).unwrap_or(""));
        o.icon = m.icon.clone();
        save_overrides(&ov);
    }
    rescan();
    Ok(id_for(&key))
}

pub fn set_hidden(universe: u64, hidden: bool) {
    let Some(g) = find(universe) else { return };
    let mut ov = load_overrides();
    ov.entry(g.key).or_default().hidden = hidden;
    save_overrides(&ov);
    rescan();
}

/// Removes a game added by hand (found games can only be hidden).
pub fn remove_custom(universe: u64) {
    let Some(g) = find(universe) else { return };
    if !g.is_custom() {
        return;
    }
    let mut f = read_custom();
    f.games.retain(|c| c.key != g.key);
    if let Ok(t) = serde_json::to_string_pretty(&f) {
        let _ = std::fs::write(custom_path(), t);
    }
    let mut ov = load_overrides();
    ov.remove(&g.key);
    save_overrides(&ov);
    rescan();
}

/// Back to the automatic icon: drops the choice and the cached lookup so the next load searches again.
pub fn reset_icon(universe: u64) {
    let Some(g) = find(universe) else { return };
    let mut ov = load_overrides();
    if let Some(o) = ov.get_mut(&g.key) {
        o.icon.clear();
        save_overrides(&ov);
    }
    let base = cache_dir("auto").join(format!("{:x}", fnv(g.key.as_bytes())));
    let _ = std::fs::remove_file(base.with_extension("png"));
    let _ = std::fs::remove_file(base.with_extension("none"));
    if g.is_custom() {
        let mut f = read_custom();
        for c in f.games.iter_mut().filter(|c| c.key == g.key) {
            c.icon.clear();
        }
        if let Ok(t) = serde_json::to_string_pretty(&f) {
            let _ = std::fs::write(custom_path(), t);
        }
    }
    rescan();
}

// >> native file picker

/// The Windows open-file dialog (blocks; call from a worker thread). `filter` is like "Images|*.png;*.jpg".
pub fn pick_file(title: &str, filter: &str) -> Option<String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let script = format!(
            r#"Add-Type -AssemblyName System.Windows.Forms
$o = New-Object Windows.Forms.Form -Property @{{ TopMost = $true; ShowInTaskbar = $false; Opacity = 0; StartPosition = 'CenterScreen' }}
$o.Show()
$d = New-Object Windows.Forms.OpenFileDialog
$d.Title = '{}'; $d.Filter = '{}'
if ($d.ShowDialog($o) -eq 'OK') {{ Write-Output $d.FileName }}
$o.Close()"#,
            title.replace('\'', ""),
            filter.replace('\'', "")
        );
        let o = std::process::Command::new("powershell").args(["-NoProfile", "-STA", "-Command", &script]).creation_flags(0x0800_0000).output().ok()?;
        let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
        return if p.is_empty() { None } else { Some(p) };
    }
    #[cfg(not(windows))]
    {
        let _ = (title, filter);
        None
    }
}

/// Copies a picture the user picked into the cache so it survives the original being moved.
pub fn import_image(path: &str) -> Result<String> {
    let bytes = std::fs::read(path)?;
    image::load_from_memory(&bytes).map_err(|_| anyhow!("That file is not a PNG, JPG or BMP picture"))?;
    let ext = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("png").to_lowercase();
    let dest = cache_dir("icons").join(format!("{:x}.{ext}", fnv(&bytes)));
    std::fs::write(&dest, bytes)?;
    Ok(format!("file://{}", dest.to_string_lossy()))
}

// >> steamgriddb

// The site's own search API (what the web page calls), read like a browser would.

const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36";

#[derive(Clone, Debug)]
pub struct SgdbGame {
    pub id: u64,
    pub name: String,
    pub steam: bool,
}

#[derive(Clone, Debug)]
pub struct SgdbIcon {
    /// 256px preview (always a PNG)
    pub thumb: String,
    /// the best picture to keep: the original when it is a PNG, else the 256px render
    pub best: String,
    pub official: bool,
    pub author: String,
    pub hearts: i64,
}

fn sgdb_agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(20)).user_agent(BROWSER_UA).build()
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// Games on SteamGridDB matching a title, best match first.
pub fn sgdb_games(term: &str) -> Vec<SgdbGame> {
    let url = format!("https://www.steamgriddb.com/api/public/search/autocomplete?term={}", urlencoding::encode(term));
    let Ok(r) = sgdb_agent().get(&url).set("Referer", "https://www.steamgriddb.com/").call() else { return Vec::new() };
    let Ok(v) = r.into_json::<Value>() else { return Vec::new() };
    let mut out: Vec<SgdbGame> = v["data"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|g| Some(SgdbGame { id: g["id"].as_u64()?, name: g["name"].as_str()?.to_string(), steam: g["types"].as_array().map(|t| t.iter().any(|x| x == "steam")).unwrap_or(false) }))
                .collect()
        })
        .unwrap_or_default();
    let want = norm(term);
    out.sort_by_key(|g| (norm(&g.name) != want, !g.steam));
    out
}

/// One page (up to `limit`) of a game's icons, hearts first.
pub fn sgdb_icons(game: u64, page: u32, limit: u32) -> Vec<SgdbIcon> {
    let body = serde_json::json!({ "game_id": [game], "order": "score_desc", "asset_type": "icon", "page": page, "limit": limit, "user_steam64": null, "user_steam64_likes": null });
    let Ok(r) = sgdb_agent().post("https://www.steamgriddb.com/api/public/search/assets").set("Origin", "https://www.steamgriddb.com").set("Referer", "https://www.steamgriddb.com/").send_json(body) else { return Vec::new() };
    let Ok(v) = r.into_json::<Value>() else { return Vec::new() };
    let mut out: Vec<SgdbIcon> = v["data"]["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|x| !x["nsfw"].as_bool().unwrap_or(false) && !x["is_deleted"].as_bool().unwrap_or(false) && !x["is_animated"].as_bool().unwrap_or(false))
                .filter_map(|x| {
                    let thumb = x["thumb"].as_str()?.to_string();
                    let url = x["url"].as_str().unwrap_or("");
                    let best = if x["mime"].as_str() == Some("image/png") && url.ends_with(".png") { url.to_string() } else { thumb.clone() };
                    Some(SgdbIcon { thumb, best, official: x["style"].as_str() == Some("official"), author: x["author"]["name"].as_str().unwrap_or("").to_string(), hearts: x["hearts"].as_i64().unwrap_or(0) })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|i| std::cmp::Reverse(i.hearts));
    out
}

/// Downloads a picture into the icon cache and returns its file:// URL.
pub fn cache_icon(url: &str) -> Result<String> {
    let dest = cache_dir("icons").join(format!("{:x}.png", fnv(url.as_bytes())));
    if !dest.exists() {
        let b = crate::api::get_bytes_anon(url)?;
        image::load_from_memory(&b).map_err(|_| anyhow!("not a picture"))?;
        std::fs::write(&dest, b)?;
    }
    Ok(format!("file://{}", dest.to_string_lossy()))
}

/// The icon picked automatically: the best official SteamGridDB icon for the title.
fn auto_icon(g: &PcGame) -> Option<String> {
    let base = cache_dir("auto").join(format!("{:x}", fnv(g.key.as_bytes())));
    let (png, none) = (base.with_extension("png"), base.with_extension("none"));
    if png.exists() {
        return Some(format!("file://{}", png.to_string_lossy()));
    }
    if none.exists() && mtime(&none) + 7 * 86400 > unix_now() {
        return None;
    }
    let found = (|| {
        // only a title that really matches: the search also returns loose hits for odd names
        let want = norm(&g.name);
        let game = sgdb_games(&g.name).into_iter().find(|x| {
            let n = norm(&x.name);
            !want.is_empty() && !n.is_empty() && (n.contains(&want) || want.contains(&n))
        })?;
        let mut icons = sgdb_icons(game.id, 0, 24);
        icons.sort_by_key(|i| (!i.official, std::cmp::Reverse(i.hearts)));
        let pick = icons.first()?;
        let b = crate::api::get_bytes_anon(&pick.best).ok()?;
        image::load_from_memory(&b).ok()?;
        std::fs::write(&png, b).ok()?;
        Some(format!("file://{}", png.to_string_lossy()))
    })();
    if found.is_none() {
        let _ = std::fs::write(&none, "");
    }
    found
}

pub fn source_of(universe: u64) -> Option<String> {
    find(universe).map(|g| g.source)
}

// >> favorites and recents

fn fav_path() -> PathBuf {
    data_dir().join("pc_favorites.txt")
}

fn lines(path: PathBuf) -> Vec<String> {
    std::fs::read_to_string(path).map(|t| t.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()).unwrap_or_default()
}

pub fn is_favorite(universe: u64) -> bool {
    find(universe).map(|g| lines(fav_path()).contains(&g.key)).unwrap_or(false)
}

pub fn set_favorite(universe: u64, on: bool) -> Result<()> {
    let g = find(universe).ok_or_else(|| anyhow!("unknown game"))?;
    let mut keys = lines(fav_path());
    keys.retain(|k| *k != g.key);
    if on {
        keys.push(g.key);
    }
    std::fs::write(fav_path(), keys.join("\n"))?;
    Ok(())
}

pub fn favorites() -> Vec<GameInfo> {
    let keys = lines(fav_path());
    visible().iter().filter(|g| keys.contains(&g.key)).map(|g| g.info()).collect()
}

fn recent_path() -> PathBuf {
    data_dir().join("pc_recent.txt")
}

/// Games started from the launcher, newest first.
pub fn recent() -> Vec<GameInfo> {
    let keys = lines(recent_path());
    let all = visible();
    keys.iter().rev().filter_map(|k| all.iter().find(|g| g.key == *k)).map(|g| g.info()).collect()
}

fn note_played(key: &str) {
    let mut keys = lines(recent_path());
    keys.retain(|k| k != key);
    keys.push(key.to_string());
    let start = keys.len().saturating_sub(30);
    let _ = std::fs::write(recent_path(), keys[start..].join("\n"));
}

// >> queries used by the api layer

pub fn all() -> Vec<GameInfo> {
    visible().iter().map(|g| g.info()).collect()
}

pub fn search(query: &str) -> Vec<GameInfo> {
    let q = query.trim().to_lowercase();
    visible().iter().filter(|g| g.name.to_lowercase().contains(&q) || g.creator.to_lowercase().contains(&q)).map(|g| g.info()).collect()
}

/// The signed-in Steam account's display name and avatar, remembered for offline starts.
pub fn steam_profile() -> Option<(String, String)> {
    let file = data_dir().join("pc_profile.json");
    let cached: Option<Value> = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok());
    let (id, persona) = steam_account()?;
    let fetched = crate::api::get_bytes_anon(&format!("https://steamcommunity.com/profiles/{id}/?xml=1")).ok().map(|b| {
        let t = String::from_utf8_lossy(&b).to_string();
        (xml_tag(&t, "steamID"), xml_tag(&t, "avatarFull"))
    });
    if let Some((n, a)) = fetched.filter(|(n, a)| !n.is_empty() && !a.is_empty()) {
        let _ = std::fs::write(&file, serde_json::json!({ "name": n, "avatar": a }).to_string());
        return Some((n, a));
    }
    match cached {
        Some(c) => Some((c["name"].as_str().unwrap_or(&persona).to_string(), c["avatar"].as_str().unwrap_or("").to_string())),
        None => Some((persona, String::new())),
    }
}

pub fn icon(universe: u64) -> Option<String> {
    let g = find(universe)?;
    if !g.icon.is_empty() {
        return Some(g.icon);
    }
    if let Some(p) = auto_icon(&g) {
        return Some(p);
    }
    // no square art anywhere: the store header, drawn cropped
    let appid = if g.steam_app_id != 0 { g.steam_app_id } else { steam_lookup(&g.name)? };
    Some(format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{appid}/header.jpg"))
}

fn lookup_cached(name: &str) -> u64 {
    let file = data_dir().join("pc_cache").join("lookups.json");
    let mut m: HashMap<String, u64> = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let k = norm(name);
    if let Some(v) = m.get(&k) {
        return *v;
    }
    let v = steam_lookup(name).unwrap_or(0);
    m.insert(k, v);
    let _ = std::fs::create_dir_all(file.parent().unwrap());
    let _ = std::fs::write(&file, serde_json::to_string(&m).unwrap_or_default());
    v
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'").replace("&nbsp;", " ")
}

/// Steam's review labels from the share of positive reviews and how many there are.
fn review_label(pct: i64, total: i64) -> &'static str {
    match (pct, total) {
        (95.., 500..) => "Overwhelmingly Positive",
        (80.., 50..) => "Very Positive",
        (80.., _) => "Positive",
        (70..=79, _) => "Mostly Positive",
        (40..=69, _) => "Mixed",
        (20..=39, _) => "Mostly Negative",
        (_, 500..) => "Overwhelmingly Negative",
        (_, 50..) => "Very Negative",
        _ => "Negative",
    }
}

pub fn details(universe: u64) -> Option<GameDetails> {
    let g = find(universe)?;
    let mut d = GameDetails {
        universe_id: universe,
        place_id: universe,
        name: g.name.clone(),
        description: g.description.clone(),
        creator: if g.creator.is_empty() { g.source.clone() } else { g.creator.clone() },
        screenshots: g.screenshots.clone(),
        is_favorited: is_favorite(universe),
        pc: true,
        ..Default::default()
    };
    let appid = if g.steam_app_id != 0 {
        g.steam_app_id
    } else if g.source == "Epic Games" {
        lookup_cached(&g.name)
    } else {
        0
    };
    let store = if appid != 0 { steam_store(appid) } else { None };
    let (mut released, mut publisher) = (String::from("Unknown"), g.source.clone());
    let mut news = 0u64;
    let mut tail = String::new();
    if let Some(s) = &store {
        if d.description.is_empty() {
            d.description = strip_tags(s["short_description"].as_str().unwrap_or(""));
        }
        if g.creator.is_empty() {
            if let Some(dev) = s["developers"][0].as_str() {
                d.creator = dev.to_string();
            }
        }
        if let Some(p) = s["publishers"][0].as_str() {
            publisher = p.to_string();
        }
        if let Some(r) = s["release_date"]["date"].as_str().filter(|r| !r.is_empty()) {
            released = r.to_string();
        }
        news = s["xblox_news"].as_u64().unwrap_or(0);
        // the store's own pictures first; your local Steam screenshots after them
        let mut shots: Vec<String> = s["screenshots"].as_array().cloned().unwrap_or_default().iter().filter_map(|x| x["path_full"].as_str().map(|u| u.to_string())).collect();
        if g.steam_app_id != 0 {
            shots.extend(steam_screenshots(g.steam_app_id));
        }
        shots.truncate(12);
        if !shots.is_empty() {
            d.screenshots = shots;
        }
        if let Some(genres) = s["genres"].as_array() {
            let names: Vec<&str> = genres.iter().filter_map(|x| x["description"].as_str()).collect();
            if !names.is_empty() {
                tail.push_str(&format!("\n\nGenres: {}", names.join(", ")));
            }
        }
        if let Some(r) = s["xblox_reviews"].as_object() {
            d.up_votes = r.get("total_positive").and_then(|v| v.as_i64()).unwrap_or(0);
            d.down_votes = r.get("total_negative").and_then(|v| v.as_i64()).unwrap_or(0);
            let total = d.up_votes + d.down_votes;
            if total > 0 {
                let pct = d.up_votes * 100 / total;
                d.rating_text = format!("{} ({pct}%)", review_label(pct, total));
            }
        }
        if let Some(m) = s["metacritic"]["score"].as_i64() {
            tail.push_str(&format!("\nMetacritic: {m}"));
        }
        let age = s["required_age"].as_str().and_then(|a| a.parse::<u32>().ok()).or(s["required_age"].as_u64().map(|a| a as u32)).unwrap_or(0);
        if age > 0 {
            d.age_rating = Some(format!("Ages {age}+"));
        }
    }
    if d.description.chars().count() > 360 {
        d.description = d.description.chars().take(357).collect::<String>() + "...";
    }
    // genres and the Metacritic score go after the (shortened) blurb
    d.description.push_str(&tail);
    if d.description.is_empty() {
        d.description = if g.install_dir.is_empty() { format!("Added from {}.", g.source) } else { format!("Installed with {} at {}.", g.source, g.install_dir) };
    }
    let updated = if g.updated > 0 { g.updated } else { news };
    d.created = released.clone();
    d.updated = fmt_date(updated);
    d.more = vec![("Last Updated".into(), d.updated.clone()), ("Release Date".into(), released), ("Publisher".into(), publisher), ("Created By".into(), d.creator.clone())];
    if g.steam_app_id != 0 {
        if let Some((done, total, rows)) = steam_achievements(g.steam_app_id) {
            d.ach_done = done;
            d.ach_total = total;
            d.achievements = rows;
        }
    }
    d.description = d.description.replace("\r\n", "\n");
    Some(d)
}

// >> launching

pub fn launch(universe: u64) -> Result<()> {
    let g = find(universe).ok_or_else(|| anyhow!("unknown game"))?;
    if g.launch.contains("://") {
        // Steam and the Epic Games Launcher both take over from here
        open::that_detached(&g.launch)?;
    } else if Path::new(&g.launch).exists() {
        let dir = Path::new(&g.launch).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        std::process::Command::new(&g.launch).current_dir(dir).spawn()?;
    } else {
        return Err(anyhow!("{} has no launch path", g.name));
    }
    note_played(&g.key);
    Ok(())
}

// >> end << //
