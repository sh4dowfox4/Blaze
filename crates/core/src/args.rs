//! Building and splitting command line arguments.

use std::collections::HashMap;

use anyhow::{Result, bail};
use stl_meta::version::ArgumentValue;
use stl_meta::{Argument, Platform, allowed};

/// Keeps the arguments whose rules match the platform.
pub(crate) fn select(arguments: &[Argument], platform: Platform) -> Vec<String> {
    let mut out = Vec::with_capacity(arguments.len());
    for argument in arguments {
        match argument {
            Argument::Plain(value) => out.push(value.clone()),
            Argument::Conditional { rules, value } if allowed(rules, platform) => match value {
                ArgumentValue::One(v) => out.push(v.clone()),
                ArgumentValue::Many(v) => out.extend(v.iter().cloned()),
            },
            Argument::Conditional { .. } => {}
        }
    }
    out
}

/// Replaces `${name}` placeholders in one argument. Unknown ones are left as is.
pub(crate) fn substitute(template: &str, values: &HashMap<&str, String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("${") {
        let Some(len) = rest[start + 2..].find('}') else {
            break;
        };
        let end = start + 2 + len;
        out.push_str(&rest[..start]);
        match values.get(&rest[start + 2..end]) {
            Some(value) => out.push_str(value),
            None => out.push_str(&rest[start..=end]),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Splits user-entered JVM arguments on whitespace, honouring quotes.
/// Backslashes are literal so that Windows paths work.
pub(crate) fn split(text: &str) -> Result<Vec<String>> {
    let mut out = Vec::with_capacity(text.split_whitespace().count().max(1));
    let mut current: Option<String> = None;
    let mut quote = None;
    for c in text.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => {
                quote = Some(c);
                current.get_or_insert_default();
            }
            (None, c) if c.is_whitespace() => out.extend(current.take()),
            (_, c) => current.get_or_insert_default().push(c),
        }
    }
    if quote.is_some() {
        bail!("JVM arguments have an unclosed quote.");
    }
    out.extend(current);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_arguments() {
        let arguments: Vec<Argument> = serde_json::from_str(
            r#"["-cp","${classpath}",
            {"rules":[{"action":"allow","os":{"name":"windows"}}],"value":["-Xss1M"]},
            {"rules":[{"action":"allow","os":{"name":"linux"}}],"value":"-Dlinux"}]"#,
        )
        .unwrap();
        assert_eq!(
            select(&arguments, Platform::LINUX),
            ["-cp", "${classpath}", "-Dlinux"]
        );
        assert_eq!(
            select(&arguments, Platform::WINDOWS),
            ["-cp", "${classpath}", "-Xss1M"]
        );

        let values = HashMap::from([("a", "1".to_owned()), ("b", "${a}".to_owned())]);
        assert_eq!(
            substitute("x=${a},${b},${c},${", &values),
            "x=1,${a},${c},${"
        );
    }

    #[test]
    fn splits_quotes() {
        let got = split(r#"-Xms1G "-Dp=C:\a b" ''"#).unwrap();
        assert_eq!(got, ["-Xms1G", r"-Dp=C:\a b", ""]);
        assert!(split("\"oops").is_err());
    }
}
