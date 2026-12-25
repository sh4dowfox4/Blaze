//! Mojang's logging configuration makes the game print log4j XML events. The
//! configuration is kept (it carries security fixes) and the XML is turned back
//! into plain lines here.

#[derive(Default)]
pub(crate) struct LogFormatter {
    event: Option<String>,
}

const OPEN: &str = "<log4j:Event";
const CLOSE: &str = "</log4j:Event>";
/// Guard against an event that never closes.
const MAX_EVENT: usize = 256 * 1024;

impl LogFormatter {
    pub fn push(&mut self, line: &str, out: &mut dyn FnMut(String)) {
        match &mut self.event {
            None if line.trim_start().starts_with(OPEN) => self.event = Some(line.to_owned()),
            None => return out(line.to_owned()),
            Some(event) => {
                event.push('\n');
                event.push_str(line);
            }
        }
        if let Some(event) = &self.event
            && (event.contains(CLOSE) || event.len() > MAX_EVENT)
        {
            format_event(event, out);
            self.event = None;
        }
    }
}

fn attribute<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let start = text.find(&format!("{name}=\""))? + name.len() + 2;
    let len = text[start..].find('"')?;
    Some(&text[start..start + len])
}

fn cdata<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let start = text.find(&format!("<log4j:{tag}><![CDATA["))? + tag.len() + 17;
    let len = text[start..].find("]]></log4j:")?;
    Some(&text[start..start + len])
}

fn format_event(event: &str, out: &mut dyn FnMut(String)) {
    let level = attribute(event, "level").unwrap_or("INFO");
    let thread = attribute(event, "thread").unwrap_or("?");
    let message = cdata(event, "Message").unwrap_or("");
    let mut lines = message.lines();
    out(format!("[{thread}/{level}] {}", lines.next().unwrap_or("")));
    lines.for_each(|l| out(l.to_owned()));
    if let Some(trace) = cdata(event, "Throwable") {
        trace.lines().for_each(|l| out(l.to_owned()));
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
            formatter.push(line, &mut |l| got.push(l));
        }
        assert_eq!(got, ["plain", "[Render thread/WARN] hello"]);
    }
}
