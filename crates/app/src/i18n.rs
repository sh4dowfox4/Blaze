//! JSON-based localization with built-in `en.json` and `ru.json` packs and
//! optional user overrides in `<data_dir>/locales/<code>.json`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

include!(concat!(env!("OUT_DIR"), "/embedded_locales.rs"));

struct Store {
    current_lang: String,
    packs: HashMap<String, HashMap<String, String>>,
}

static STORE: OnceLock<RwLock<Store>> = OnceLock::new();
static LOCALES_DIR: OnceLock<PathBuf> = OnceLock::new();
static LAST_REFRESH: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

fn parse_pack(raw: &str) -> HashMap<String, String> {
    serde_json::from_str(raw).unwrap_or_default()
}

fn store() -> &'static RwLock<Store> {
    STORE.get_or_init(|| {
        let mut packs = HashMap::new();
        for &(code, raw) in EMBEDDED_LOCALES {
            packs.insert(code.to_owned(), parse_pack(raw));
        }
        RwLock::new(Store {
            current_lang: "en".to_owned(),
            packs,
        })
    })
}

/// Loads any custom `<data_dir>/locales/*.json` packs over the built-in defaults.
pub fn init(data_dir: &Path) {
    let locales_dir = data_dir.join("locales");
    let _ = std::fs::create_dir_all(&locales_dir);
    let _ = LOCALES_DIR.set(locales_dir);
    reload_custom();
}

/// Re-reads `<data_dir>/locales/*.json` so newly added language packs appear
/// without restarting the launcher. Built-in `en`/`ru` packs stay as fallbacks.
pub fn refresh_custom() {
    let last = LAST_REFRESH.get_or_init(|| Mutex::new(None));
    let now = Instant::now();
    {
        let mut guard = last.lock().unwrap();
        if guard.is_some_and(|previous| now.duration_since(previous) < Duration::from_secs(2)) {
            return;
        }
        *guard = Some(now);
    }
    reload_custom();
}

/// Re-reads `<data_dir>/locales/*.json` immediately.
pub fn reload_custom() {
    let Some(locales_dir) = LOCALES_DIR.get() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(locales_dir) else {
        return;
    };
    let mut loaded = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_json = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
        if !is_json {
            continue;
        }
        let Some(code) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
        else {
            continue;
        };
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let custom = parse_pack(&raw);
        if custom.is_empty() {
            continue;
        }
        loaded.push((code, custom));
    }
    let mut guard = store().write().unwrap();
    for (code, custom) in loaded {
        let target = guard.packs.entry(code).or_default();
        for (k, v) in custom {
            target.insert(k, v);
        }
    }
}

/// Lists every loaded language pack as `(code, native display name)`.
/// The display name comes from the pack's own `language.name` key (falling back
/// to the upper-cased code), so dropping `<code>.json` into the locales folder
/// is enough to add a new language.
pub fn available_languages() -> Vec<(String, String)> {
    let guard = store().read().unwrap();
    let mut out: Vec<(String, String)> = guard
        .packs
        .iter()
        .map(|(code, pack)| {
            let name = pack
                .get("language.name")
                .map(String::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| code.to_ascii_uppercase());
            (code.clone(), name)
        })
        .collect();
    out.sort_by(|left, right| {
        let rank = |code: &str| match code {
            "en" => 0u8,
            "ru" => 1u8,
            _ => 2u8,
        };
        rank(&left.0)
            .cmp(&rank(&right.0))
            .then_with(|| left.0.cmp(&right.0))
    });
    out
}

pub fn set_language(lang: &str) {
    let code = if lang.trim().is_empty() {
        "en"
    } else {
        lang.trim()
    };
    let mut guard = store().write().unwrap();
    if guard.current_lang != code {
        guard.current_lang = code.to_ascii_lowercase();
    }
}

/// Looks up a translation key in the active language pack, falling back to `en`,
/// and finally returning the key itself if missing.
pub fn tr(key: &str) -> String {
    let guard = store().read().unwrap();
    if let Some(pack) = guard.packs.get(&guard.current_lang)
        && let Some(val) = pack.get(key)
    {
        return val.clone();
    }
    if let Some(en) = guard.packs.get("en")
        && let Some(val) = en.get(key)
    {
        return val.clone();
    }
    key.to_owned()
}
