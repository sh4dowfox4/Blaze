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
        let (group, artifact, version, classifier, ext) = (
            self.group,
            self.artifact,
            self.version,
            self.classifier,
            self.ext,
        );
        let suffix_len = classifier.map_or(0, |c| 1 + c.len());
        let mut out = String::with_capacity(
            group.len() + artifact.len() * 2 + version.len() * 2 + suffix_len + ext.len() + 6,
        );
        for (index, part) in group.split('.').enumerate() {
            if index > 0 {
                out.push('/');
            }
            out.push_str(part);
        }
        out.push('/');
        out.push_str(artifact);
        out.push('/');
        out.push_str(version);
        out.push('/');
        out.push_str(artifact);
        out.push('-');
        out.push_str(version);
        if let Some(classifier) = classifier {
            out.push('-');
            out.push_str(classifier);
        }
        out.push('.');
        out.push_str(ext);
        out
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
