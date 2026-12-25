//! Mojang's logging configuration makes the game print log4j XML events. The
//! configuration is kept (it carries security fixes) and the XML is turned back
//! into plain lines here.

use std::fmt::Write as _;

#[derive(Default)]
pub(crate) struct LogFormatter {
    event: String,
    rendered: String,
    in_event: bool,
}

const OPEN: &str = "<log4j:Event";
const CLOSE: &str = "</log4j:Event>";
/// Guard against an event that never closes.
const MAX_EVENT: usize = 256 * 1024;

impl LogFormatter {
    pub fn push(
        &mut self,
        line: &str,
        out: &mut impl FnMut(&str),
    ) {
        if self.in_event {
            self.event.push('\n');
            self.event.push_str(line);
        } else if line.trim_start().starts_with(OPEN) {
            self.event.clear();
            self.event.push_str(line);
            self.in_event = true;
        } else {
            out(line);
            return;
        }

        if self.event.contains(CLOSE)
            || self.event.len() > MAX_EVENT
        {
            format_event(
                &self.event,
                &mut self.rendered,
                out,
            );

            // Retain capacity for the next event.
            self.event.clear();
            self.in_event = false;
        }
    }
}

fn attribute<'a>(
    text: &'a str,
    name: &str,
) -> Option<&'a str> {
    let mut search_from = 0;

    while let Some(offset) = text[search_from..].find(name) {
        let start = search_from + offset;

        let boundary = start == 0
            || text.as_bytes()[start - 1].is_ascii_whitespace();

        let value_start = start + name.len();

        if boundary && text[value_start..].starts_with("=\"") {
            let value_start = value_start + 2;
            let end = text[value_start..].find('"')?;

            return Some(&text[value_start..value_start + end]);
        }

        search_from = value_start;
    }

    None
}


fn cdata<'a>(
    text: &'a str,
    tag: &str,
) -> Option<&'a str> {
    let marker = match tag {
        "Message" => "<log4j:Message><![CDATA[",
        "Throwable" => "<log4j:Throwable><![CDATA[",
        _ => return None,
    };

    let start = text.find(marker)? + marker.len();
    let len = text[start..].find("]]></log4j:")?;

    Some(&text[start..start + len])
}

fn format_event(
    event: &str,
    rendered: &mut String,
    out: &mut impl FnMut(&str),
) {
    let level = attribute(event, "level")
        .unwrap_or("INFO");

    let thread = attribute(event, "thread")
        .unwrap_or("?");

    let message = cdata(event, "Message")
        .unwrap_or("");

    let mut lines = message.lines();

    rendered.clear();

    let _ = write!(
        rendered,
        "[{thread}/{level}] {}",
        lines.next().unwrap_or("")
    );

    out(rendered);

    for line in lines {
        out(line);
    }

    if let Some(trace) = cdata(event, "Throwable") {
        for line in trace.lines() {
            out(line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_xml_events() {
        let mut formatter = LogFormatter::default();
        let mut got = Vec::new();

        for line in [
            "plain",
            r#"<log4j:Event logger="a" timestamp="1" level="WARN" thread="Render thread">"#,
            "  <log4j:Message><![CDATA[hello]]></log4j:Message>",
            "</log4j:Event>",
        ] {
            formatter.push(line, &mut |l| got.push(l.to_owned()));
        }

        assert_eq!(got, ["plain", "[Render thread/WARN] hello"]);
    }
}