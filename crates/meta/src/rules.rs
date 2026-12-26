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
    pub const WINDOWS_ARM64: Self = Self {
        os: "windows",
        arch: "aarch64",
    };
    pub const LINUX: Self = Self {
        os: "linux",
        arch: "x86_64",
    };
    pub const LINUX_ARM64: Self = Self {
        os: "linux",
        arch: "aarch64",
    };
    pub const MACOS_X64: Self = Self {
        os: "osx",
        arch: "x86_64",
    };
    pub const MACOS_ARM64: Self = Self {
        os: "osx",
        arch: "aarch64",
    };

    pub fn current() -> Self {
        if cfg!(target_os = "windows") {
            if cfg!(target_arch = "aarch64") {
                Self::WINDOWS_ARM64
            } else {
                Self::WINDOWS
            }
        } else if cfg!(target_os = "macos") {
            if cfg!(target_arch = "aarch64") {
                Self::MACOS_ARM64
            } else {
                Self::MACOS_X64
            }
        } else if cfg!(target_arch = "aarch64") {
            Self::LINUX_ARM64
        } else {
            Self::LINUX
        }
    }

    pub fn classpath_separator(self) -> &'static str {
        if self.os == "windows" { ";" } else { ":" }
    }

    /// Preferred Mojang Java runtime keys in fallback order (e.g. ARM64 falls
    /// back to Rosetta / x64 builds when an older JRE has no native arm64 entry).
    pub fn runtime_keys(self) -> &'static [&'static str] {
        match (self.os, self.arch) {
            ("windows", "aarch64") => &["windows-arm64", "windows-x64"],
            ("windows", _) => &["windows-x64"],
            ("osx", "aarch64") => &["mac-os-arm64", "mac-os"],
            ("osx", _) => &["mac-os"],
            _ => &["linux"],
        }
    }

    /// Primary key used by Mojang's Java runtime list.
    pub fn runtime_key(self) -> &'static str {
        self.runtime_keys()[0]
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
            && os.arch.as_deref().is_none_or(|a| {
                a == platform.arch
                    || (matches!(a, "arm64" | "aarch64")
                        && matches!(platform.arch, "arm64" | "aarch64"))
            })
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

    #[test]
    fn macos_and_arm64_rules_and_runtime_keys() {
        let mac_arm = Platform::MACOS_ARM64;
        let only_osx = rules(r#"[{"action":"allow","os":{"name":"osx"}}]"#);
        assert!(allowed(&only_osx, mac_arm));
        assert!(!allowed(&only_osx, Platform::LINUX));

        let arm_rule = rules(r#"[{"action":"allow","os":{"name":"osx","arch":"arm64"}}]"#);
        assert!(allowed(&arm_rule, mac_arm));
        assert!(!allowed(&arm_rule, Platform::MACOS_X64));

        assert_eq!(mac_arm.runtime_keys(), &["mac-os-arm64", "mac-os"]);
        assert_eq!(Platform::MACOS_X64.runtime_keys(), &["mac-os"]);
        assert_eq!(
            Platform::WINDOWS_ARM64.runtime_keys(),
            &["windows-arm64", "windows-x64"]
        );
        assert_eq!(Platform::WINDOWS.runtime_key(), "windows-x64");
        assert_eq!(Platform::LINUX.runtime_key(), "linux");
    }
}
