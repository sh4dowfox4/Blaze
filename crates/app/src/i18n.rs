//! JSON-based localization with built-in `en.json` and `ru.json` packs and
//! optional user overrides in `<data_dir>/locales/<code>.json`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{OnceLock, RwLock};

const EN_JSON: &str = include_str!("../../../assets/locales/en.json");
const RU_JSON: &str = include_str!("../../../assets/locales/ru.json");

struct Store {
    current_lang: String,
    packs: HashMap<String, HashMap<String, String>>,
}

static STORE: OnceLock<RwLock<Store>> = OnceLock::new();

fn parse_pack(raw: &str) -> HashMap<String, String> {
    serde_json::from_str(raw).unwrap_or_default()
}

fn store() -> &'static RwLock<Store> {
    STORE.get_or_init(|| {
        let mut packs = HashMap::new();
        packs.insert("en".to_owned(), parse_pack(EN_JSON));
        packs.insert("ru".to_owned(), parse_pack(RU_JSON));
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
    let Ok(entries) = std::fs::read_dir(&locales_dir) else {
        return;
    };
    let mut guard = store().write().unwrap();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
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
        let target = guard.packs.entry(code).or_default();
        for (k, v) in custom {
            target.insert(k, v);
        }
    }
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
