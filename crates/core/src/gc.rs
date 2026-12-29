//! Garbage collector compatibility rules and JVM flag selection.

use std::path::Path;

/// `(id, display_label_en, display_label_ru)`
pub const GC_OPTIONS: &[(&str, &str, &str)] = &[
    (
        "auto",
        "Automatic (JVM default)",
        "Автоматически (по умолчанию)",
    ),
    ("g1gc", "G1GC (Java 8+)", "G1GC (Java 8+)"),
    ("zgc", "ZGC (Java 15+)", "ZGC (Java 15+)"),
    (
        "zgc_gen",
        "Generational ZGC (Java 21+)",
        "Generational ZGC (Java 21+)",
    ),
    (
        "shenandoah",
        "Shenandoah (Java 12+)",
        "Shenandoah (Java 12+)",
    ),
    ("parallel", "ParallelGC (Java 8+)", "ParallelGC (Java 8+)"),
    ("serial", "SerialGC (Java 8+)", "SerialGC (Java 8+)"),
    ("cms", "CMS (Java 8–11 only)", "CMS (только Java 8–11)"),
];

/// Checks whether `gc` is compatible with the given Java major version and VM (`hotspot`, `openj9`, `graalvm`).
pub fn check_gc_compatibility(gc: &str, java_major: u8, vm: &str) -> Result<(), &'static str> {
    let gc_norm = gc.trim().to_ascii_lowercase();
    let vm_norm = vm.trim().to_ascii_lowercase();

    if gc_norm.is_empty() || gc_norm == "auto" {
        return Ok(());
    }
    if vm_norm == "openj9" {
        return Err("OpenJ9 does not use HotSpot GC flags");
    }

    match gc_norm.as_str() {
        "g1gc" | "parallel" | "serial" => Ok(()),
        "zgc" => {
            if java_major >= 15 {
                Ok(())
            } else {
                Err("Requires Java 15+")
            }
        }
        "zgc_gen" => {
            if java_major >= 21 {
                Ok(())
            } else {
                Err("Requires Java 21+")
            }
        }
        "shenandoah" => {
            if vm_norm == "graalvm" {
                Err("Not included in GraalVM CE")
            } else if java_major >= 12 {
                Ok(())
            } else {
                Err("Requires Java 12+")
            }
        }
        "cms" => {
            if java_major <= 13 {
                Ok(())
            } else {
                Err("Removed in Java 14+ (Java 8–11 only)")
            }
        }
        _ => Ok(()),
    }
}

/// Returns the JVM arguments for `gc` when compatible with `java_major` and `vm`.
pub fn gc_jvm_args(gc: &str, java_major: u8, vm: &str) -> Vec<String> {
    if check_gc_compatibility(gc, java_major, vm).is_err() {
        return Vec::new();
    }
    match gc.trim().to_ascii_lowercase().as_str() {
        "g1gc" => vec!["-XX:+UseG1GC".into()],
        "zgc" => vec!["-XX:+UseZGC".into()],
        "zgc_gen" => {
            if java_major >= 24 {
                // Generational ZGC is the sole ZGC mode starting in Java 24.
                vec!["-XX:+UseZGC".into()]
            } else {
                vec!["-XX:+UseZGC".into(), "-XX:+ZGenerational".into()]
            }
        }
        "shenandoah" => vec!["-XX:+UseShenandoahGC".into()],
        "parallel" => vec!["-XX:+UseParallelGC".into()],
        "serial" => vec!["-XX:+UseSerialGC".into()],
        "cms" => vec!["-XX:+UseConcMarkSweepGC".into()],
        _ => Vec::new(),
    }
}

/// Information parsed from `java -version`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JavaProbe {
    pub major: u8,
    pub vm: String,
    pub raw: String,
}

/// Parses combined stdout/stderr from `java -version`.
pub fn parse_java_version_output(output: &str) -> Option<JavaProbe> {
    let lower = output.to_ascii_lowercase();
    let vm = if lower.contains("openj9") || lower.contains("semeru") {
        "openj9".to_owned()
    } else if lower.contains("graalvm") {
        "graalvm".to_owned()
    } else {
        "hotspot".to_owned()
    };

    // Look for quoted version string, e.g. `version "21.0.6"` or `version "1.8.0_402"`.
    let version_str = lower.split("version \"").nth(1)?.split('"').next()?;
    let mut parts = version_str
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty());
    let first = parts.next()?.parse::<u8>().ok()?;
    let major = if first == 1 {
        parts.next()?.parse::<u8>().ok()?
    } else {
        first
    };

    Some(JavaProbe {
        major,
        vm,
        raw: output.trim().to_owned(),
    })
}

/// Returns a human-readable display name for a Blaze-managed Java runtime folder.
pub fn format_java_runtime_name(component: &str) -> String {
    match component {
        "jre-legacy" => "Mojang · Java 8".to_owned(),
        "java-runtime-alpha" => "Mojang · Java 16".to_owned(),
        "java-runtime-beta" | "java-runtime-gamma" | "java-runtime-gamma-snapshot" => {
            "Mojang · Java 17".to_owned()
        }
        "java-runtime-delta" => "Mojang · Java 21".to_owned(),
        "java-runtime-epsilon" => "Mojang · Java 25".to_owned(),
        other => {
            let mut parts = other.split('-');
            if let (Some(dist), Some(ver), Some(vm)) = (parts.next(), parts.next(), parts.next())
                && parts.next().is_none()
                && ver.chars().all(|c| c.is_ascii_digit())
            {
                let dist_name = match dist {
                    "temurin" => "Adoptium Temurin",
                    "zulu" => "Azul Zulu",
                    "liberica" => "BellSoft Liberica",
                    "graalvm" => "GraalVM CE",
                    "mojang" => "Mojang",
                    _ => return format!("Blaze · {other}"),
                };
                return match vm {
                    "openj9" => format!("{dist_name} · Java {ver} (OpenJ9)"),
                    _ => format!("{dist_name} · Java {ver}"),
                };
            }
            format!("Blaze · {other}")
        }
    }
}

/// Best-effort heuristic to infer the Java major version from a runtime path.
pub fn infer_java_major_from_path(path: &Path) -> Option<u8> {
    let s = path.to_string_lossy().to_ascii_lowercase();
    if s.contains("java-runtime-epsilon")
        || s.contains("jdk-25")
        || s.contains("-25-")
        || s.contains("java-25")
        || s.contains("jre25")
        || s.contains("jdk25")
        || s.contains("jre-25")
    {
        return Some(25);
    }
    if s.contains("java-runtime-delta")
        || s.contains("jdk-21")
        || s.contains("-21-")
        || s.contains("java-21")
        || s.contains("jre21")
        || s.contains("jdk21")
        || s.contains("jre-21")
    {
        return Some(21);
    }
    if s.contains("java-runtime-gamma")
        || s.contains("java-runtime-beta")
        || s.contains("jdk-17")
        || s.contains("-17-")
        || s.contains("java-17")
        || s.contains("jre17")
        || s.contains("jdk17")
        || s.contains("jre-17")
    {
        return Some(17);
    }
    if s.contains("java-runtime-alpha")
        || s.contains("jdk-16")
        || s.contains("-16-")
        || s.contains("java-16")
    {
        return Some(16);
    }
    if s.contains("jdk-11")
        || s.contains("-11-")
        || s.contains("java-11")
        || s.contains("jre11")
        || s.contains("jdk11")
        || s.contains("jre-11")
    {
        return Some(11);
    }
    if s.contains("jre-legacy")
        || s.contains("jdk-8")
        || s.contains("jdk1.8")
        || s.contains("jre1.8")
        || s.contains("-8-")
        || s.contains("java-8")
        || s.contains("jre8")
        || s.contains("jdk8")
        || s.contains("jre-8")
    {
        return Some(8);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_gc_compatibility_by_java_version_and_vm() {
        assert!(check_gc_compatibility("auto", 8, "openj9").is_ok());
        assert!(check_gc_compatibility("g1gc", 8, "hotspot").is_ok());
        assert!(check_gc_compatibility("g1gc", 21, "graalvm").is_ok());
        assert!(check_gc_compatibility("g1gc", 21, "openj9").is_err());

        assert!(check_gc_compatibility("zgc", 11, "hotspot").is_err());
        assert!(check_gc_compatibility("zgc", 17, "hotspot").is_ok());

        assert!(check_gc_compatibility("zgc_gen", 17, "hotspot").is_err());
        assert!(check_gc_compatibility("zgc_gen", 21, "hotspot").is_ok());

        assert!(check_gc_compatibility("shenandoah", 8, "hotspot").is_err());
        assert!(check_gc_compatibility("shenandoah", 17, "hotspot").is_ok());
        assert!(check_gc_compatibility("shenandoah", 21, "graalvm").is_err());

        assert!(check_gc_compatibility("cms", 8, "hotspot").is_ok());
        assert!(check_gc_compatibility("cms", 11, "hotspot").is_ok());
        assert!(check_gc_compatibility("cms", 17, "hotspot").is_err());
    }

    #[test]
    fn generates_expected_jvm_flags_only_when_compatible() {
        assert_eq!(gc_jvm_args("g1gc", 21, "hotspot"), vec!["-XX:+UseG1GC"]);
        assert_eq!(
            gc_jvm_args("zgc_gen", 21, "hotspot"),
            vec!["-XX:+UseZGC", "-XX:+ZGenerational"]
        );
        assert_eq!(gc_jvm_args("zgc_gen", 25, "hotspot"), vec!["-XX:+UseZGC"]);
        assert!(gc_jvm_args("zgc_gen", 17, "hotspot").is_empty());
        assert!(gc_jvm_args("g1gc", 21, "openj9").is_empty());
        assert_eq!(
            gc_jvm_args("cms", 8, "hotspot"),
            vec!["-XX:+UseConcMarkSweepGC"]
        );
    }

    #[test]
    fn parses_java_version_and_vm_flavors() {
        let j8 = parse_java_version_output(
            "openjdk version \"1.8.0_402\"\nOpenJDK Runtime Environment (build 1.8.0_402)",
        )
        .unwrap();
        assert_eq!(j8.major, 8);
        assert_eq!(j8.vm, "hotspot");

        let j21_openj9 = parse_java_version_output(
            "openjdk version \"21.0.5\" 2024-10-15\nEclipse OpenJ9 VM (build openj9-0.48.0)",
        )
        .unwrap();
        assert_eq!(j21_openj9.major, 21);
        assert_eq!(j21_openj9.vm, "openj9");

        let j25_graal = parse_java_version_output(
            "openjdk version \"25.0.1\" 2025-10-21\nOpenJDK Runtime Environment GraalVM CE 25.0.1+8.1",
        )
        .unwrap();
        assert_eq!(j25_graal.major, 25);
        assert_eq!(j25_graal.vm, "graalvm");
    }

    #[test]
    fn formats_managed_java_runtime_names() {
        assert_eq!(format_java_runtime_name("jre-legacy"), "Mojang · Java 8");
        assert_eq!(
            format_java_runtime_name("java-runtime-gamma"),
            "Mojang · Java 17"
        );
        assert_eq!(
            format_java_runtime_name("java-runtime-delta"),
            "Mojang · Java 21"
        );
        assert_eq!(
            format_java_runtime_name("java-runtime-epsilon"),
            "Mojang · Java 25"
        );
        assert_eq!(
            format_java_runtime_name("graalvm-21-graalvm"),
            "GraalVM CE · Java 21"
        );
        assert_eq!(
            format_java_runtime_name("temurin-17-openj9"),
            "Adoptium Temurin · Java 17 (OpenJ9)"
        );
        assert_eq!(
            format_java_runtime_name("zulu-21-hotspot"),
            "Azul Zulu · Java 21"
        );
        assert_eq!(format_java_runtime_name("custom-jdk"), "Blaze · custom-jdk");
    }

    #[test]
    fn infers_java_major_version_from_paths() {
        assert_eq!(
            infer_java_major_from_path(Path::new("/data/java/java-runtime-epsilon/bin/java")),
            Some(25)
        );
        assert_eq!(
            infer_java_major_from_path(Path::new("/data/java/java-runtime-delta/bin/java")),
            Some(21)
        );
        assert_eq!(
            infer_java_major_from_path(Path::new("/data/java/graalvm-17-graalvm/bin/java")),
            Some(17)
        );
        assert_eq!(
            infer_java_major_from_path(Path::new("/data/java/temurin-11-hotspot/bin/java")),
            Some(11)
        );
        assert_eq!(
            infer_java_major_from_path(Path::new("/data/java/jre-legacy/bin/java")),
            Some(8)
        );
        assert_eq!(infer_java_major_from_path(Path::new("/usr/bin/java")), None);
    }
}
