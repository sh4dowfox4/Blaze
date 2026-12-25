use anyhow::{Result, bail};

/// A `group:artifact:version[:classifier][@ext]` library name.
pub struct Coordinate<'a> {
    group: &'a str,
    artifact: &'a str,
    version: &'a str,
    classifier: Option<&'a str>,
    ext: &'a str,
}

impl<'a> Coordinate<'a> {
    pub fn parse(name: &'a str) -> Result<Self> {
        let (name, ext) = name.split_once('@').unwrap_or((name, "jar"));
        let mut parts = name.split(':');
        let (Some(group), Some(artifact), Some(version)) =
            (parts.next(), parts.next(), parts.next())
        else {
            bail!("invalid library name: {name}");
        };
        Ok(Self {
            group,
            artifact,
            version,
            classifier: parts.next(),
            ext,
        })
    }

    pub fn path(&self) -> String {
        let group = self.group.replace('.', "/");
        let Self {
            artifact,
            version,
            ext,
            ..
        } = self;
        let suffix = self.classifier.map(|c| format!("-{c}")).unwrap_or_default();
        format!("{group}/{artifact}/{version}/{artifact}-{version}{suffix}.{ext}")
    }

    /// Identity without the version, used to let a loader override a library.
    pub fn key(&self) -> String {
        let classifier = self.classifier.unwrap_or("");
        format!("{}:{}:{classifier}", self.group, self.artifact)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        let c = Coordinate::parse("org.lwjgl:lwjgl:3.3.1:natives-linux").unwrap();
        assert_eq!(
            c.path(),
            "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-linux.jar"
        );
        assert!(Coordinate::parse("nope").is_err());
    }
}
