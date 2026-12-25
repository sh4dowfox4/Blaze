use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Platform {
    /// Mojang's operating system name: "windows", "linux" or "osx".
    pub os: &'static str,
    pub arch: &'static str,
}

impl Platform {
    pub const WINDOWS: Self = Self {
        os: "windows",
        arch: "x86_64",
    };
    pub const LINUX: Self = Self {
        os: "linux",
        arch: "x86_64",
    };

    pub fn current() -> Self {
        if cfg!(windows) {
            Self::WINDOWS
        } else {
            Self::LINUX
        }
    }

    pub fn classpath_separator(self) -> &'static str {
        if self.os == "windows" { ";" } else { ":" }
    }

    /// Key used by Mojang's Java runtime list.
    pub fn runtime_key(self) -> &'static str {
        if self.os == "windows" {
            "windows-x64"
        } else {
            "linux"
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rule {
    action: String,
    os: Option<OsRule>,
    features: Option<std::collections::HashMap<String, bool>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct OsRule {
    name: Option<String>,
    arch: Option<String>,
    version: Option<String>,
}

impl Rule {
    fn matches(&self, platform: Platform) -> bool {
        // No optional features (demo, custom resolution, quick play) are enabled.
        if self
            .features
            .as_ref()
            .is_some_and(|f| f.values().any(|wanted| *wanted))
        {
            return false;
        }
        let Some(os) = &self.os else { return true };
        // OS version patterns only select cosmetic arguments; treat as unmatched.
        os.version.is_none()
            && os.name.as_deref().is_none_or(|n| n == platform.os)
            && os.arch.as_deref().is_none_or(|a| a == platform.arch)
    }
}

/// Mojang semantics: no rules means allowed; otherwise the last matching rule
/// decides and the default is disallow.
pub fn allowed(rules: &[Rule], platform: Platform) -> bool {
    rules.is_empty()
        || rules
            .iter()
            .rev()
            .find(|r| r.matches(platform))
            .is_some_and(|r| r.action == "allow")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(json: &str) -> Vec<Rule> {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn platform_rules() {
        let (w, l) = (Platform::WINDOWS, Platform::LINUX);
        assert!(allowed(&[], l));
        let only_windows = rules(r#"[{"action":"allow","os":{"name":"windows"}}]"#);
        assert!(allowed(&only_windows, w) && !allowed(&only_windows, l));
        let not_osx = rules(r#"[{"action":"allow"},{"action":"disallow","os":{"name":"osx"}}]"#);
        assert!(allowed(&not_osx, w) && allowed(&not_osx, l));
        let x86 = rules(r#"[{"action":"allow","os":{"arch":"x86"}}]"#);
        assert!(!allowed(&x86, l));
        let demo = rules(r#"[{"action":"allow","features":{"is_demo_user":true}}]"#);
        assert!(!allowed(&demo, l));
    }
}
