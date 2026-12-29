//! Markdown/HTML description parser and URL normalization for catalog projects.

use stl_core::CatalogProvider;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DescriptionBlock {
    Heading(u8, String),
    CenteredHeading(u8, String),
    Paragraph(String),
    CenteredParagraph(String),
    ListItem(String),
    Quote(String),
    Code(String),
    Rule,
    Image(String),
    BadgeImage {
        image_url: String,
        label: String,
    },
    ImageLink {
        image_url: String,
        target_url: String,
    },
    BadgeLink {
        image_url: String,
        target_url: String,
        label: String,
    },
    TableRow(Vec<String>),
}

pub(crate) fn parse_description_blocks(
    raw: &str,
    provider: CatalogProvider,
) -> Vec<DescriptionBlock> {
    let lower = raw.to_ascii_lowercase();
    // Some proxy responses HTML-escape the whole README. Detect the decoded
    // tag set rather than maintaining a partial list that misses inline tags
    // such as `<strong>` and `<em>`.
    let escaped_html = lower.contains("&lt;")
        && has_supported_html_tag(&decode_html_entities(raw).to_ascii_lowercase());
    // Modrinth bodies can be Markdown with standalone raw HTML void tags,
    // especially `<img ...><br>`. Those tags have no closing counterpart, so
    // testing only for `</...>` incorrectly sent the whole README to the
    // Markdown text path and exposed literal HTML to the user.
    let contains_html_tag = has_supported_html_tag(&lower);
    let is_html = provider == CatalogProvider::CurseForge
        || escaped_html
        || contains_html_tag
        || (raw.contains('<') && raw.contains("</"));
    if is_html {
        parse_html_description(raw, provider)
    } else {
        parse_markdown_description(raw, provider)
    }
}

/// Expects `lower` to already be ASCII-lowercased by the caller.
fn has_supported_html_tag(lower: &str) -> bool {
    const TAGS: &[&str] = &[
        "a",
        "p",
        "div",
        "span",
        "img",
        "br",
        "hr",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "ul",
        "ol",
        "li",
        "table",
        "thead",
        "tbody",
        "tr",
        "td",
        "th",
        "pre",
        "blockquote",
        "center",
        "section",
        "article",
        "figure",
        "figcaption",
        "details",
        "summary",
        "dl",
        "dt",
        "dd",
        "picture",
        "source",
        "strong",
        "b",
        "em",
        "i",
        "del",
        "s",
        "strike",
        "code",
        "u",
        "small",
        "sup",
        "sub",
        "kbd",
        "mark",
        "font",
        "header",
        "footer",
        "main",
        "nav",
        "aside",
        "video",
        "audio",
        "iframe",
        "caption",
        "colgroup",
        "thead",
        "tbody",
        "tfoot",
        "abbr",
        "cite",
        "q",
        "time",
        "address",
    ];
    let mut rest = lower;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        let token = rest.trim_start_matches('/');
        let name_end = token
            .find(|character: char| {
                character.is_ascii_whitespace() || character == '/' || character == '>'
            })
            .unwrap_or(token.len());
        let name = &token[..name_end];
        if TAGS.contains(&name) {
            return true;
        }
        if let Some(end) = rest.find('>') {
            rest = &rest[end + 1..];
        } else {
            break;
        }
    }
    false
}

fn parse_markdown_description(raw: &str, provider: CatalogProvider) -> Vec<DescriptionBlock> {
    let mut blocks = Vec::new();
    let mut paragraph = Vec::new();
    let mut code = Vec::new();
    let mut in_code = false;
    let mut in_table = false;
    let mut pending_table_header: Option<Vec<String>> = None;

    let flush_paragraph = |paragraph: &mut Vec<String>, blocks: &mut Vec<DescriptionBlock>| {
        if !paragraph.is_empty() {
            let text = clean_markdown_inline(&paragraph.join(" "));
            if !text.trim().is_empty() {
                blocks.push(DescriptionBlock::Paragraph(text));
            }
            paragraph.clear();
        }
    };

    for raw_line in raw.lines() {
        let line = raw_line.trim_end();
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            if let Some(header) = pending_table_header.take() {
                paragraph.push(header.join(" | "));
            }
            flush_paragraph(&mut paragraph, &mut blocks);
            in_table = false;
            if in_code {
                blocks.push(DescriptionBlock::Code(code.join("\n")));
                code.clear();
                in_code = false;
            } else {
                in_code = true;
            }
            continue;
        }
        if in_code {
            code.push(line.to_owned());
            continue;
        }

        // Markdown descriptions frequently mix ordinary prose with linked
        // image badges: [![Download](badge.svg)](files-url). Consume the whole
        // nested token so its closing ](url) never leaks into the visible text.
        let mut remaining = trimmed;
        let mut found_image = false;
        loop {
            let linked_start = remaining.find("[![");
            let image_start = remaining.find("![");
            let start = match (linked_start, image_start) {
                (Some(linked), Some(image)) => Some(linked.min(image)),
                (Some(linked), None) => Some(linked),
                (None, Some(image)) => Some(image),
                (None, None) => None,
            };
            let Some(start) = start else { break };
            let Some((consumed, alt, raw_image_url, raw_target_url)) =
                parse_markdown_image_token(&remaining[start..])
            else {
                break;
            };

            let before = remaining[..start].trim();
            if !before.is_empty() {
                paragraph.push(before.to_owned());
            }
            flush_paragraph(&mut paragraph, &mut blocks);

            if let Some(image_url) = normalize_description_image_url(&raw_image_url, provider) {
                if let Some(target) = raw_target_url
                    .as_deref()
                    .and_then(|value| normalize_description_link_url(value, provider))
                {
                    if is_badge_image_url(&image_url)
                        || is_svg_image_url(&image_url)
                        || is_description_badge_target_url(&target)
                        || is_description_badge_label(&alt)
                    {
                        let label = normalize_description_text(&alt)
                            .trim_start_matches("Image:")
                            .trim()
                            .to_owned();
                        blocks.push(DescriptionBlock::BadgeLink {
                            image_url,
                            target_url: target,
                            label: if label.is_empty() {
                                "Open link".to_owned()
                            } else {
                                label
                            },
                        });
                    } else {
                        blocks.push(DescriptionBlock::ImageLink {
                            image_url,
                            target_url: target,
                        });
                    }
                } else if is_badge_image_url(&image_url) || is_description_badge_label(&alt) {
                    let label = normalize_description_text(&alt)
                        .trim_start_matches("Image:")
                        .trim()
                        .to_owned();
                    blocks.push(DescriptionBlock::BadgeImage {
                        image_url,
                        label: if label.is_empty() {
                            "Project link".to_owned()
                        } else {
                            label
                        },
                    });
                } else if is_svg_image_url(&image_url) {
                    blocks.push(DescriptionBlock::Rule);
                } else {
                    blocks.push(DescriptionBlock::Image(image_url));
                }
            } else if !alt.trim().is_empty() {
                blocks.push(DescriptionBlock::Paragraph(normalize_description_text(
                    &alt,
                )));
            }

            remaining = &remaining[start + consumed..];
            found_image = true;
        }
        if found_image {
            if !remaining.trim().is_empty() {
                paragraph.push(remaining.trim().to_owned());
            }
            continue;
        }

        if in_table {
            if let Some(cells) = markdown_table_cells(trimmed) {
                blocks.push(DescriptionBlock::TableRow(
                    cells
                        .into_iter()
                        .map(|cell| clean_markdown_inline(&cell))
                        .collect(),
                ));
                continue;
            }
            in_table = false;
        }

        if let Some(header) = pending_table_header.take() {
            if is_markdown_table_separator(trimmed) {
                flush_paragraph(&mut paragraph, &mut blocks);
                blocks.push(DescriptionBlock::TableRow(
                    header
                        .into_iter()
                        .map(|cell| format!("**{}**", clean_markdown_inline(&cell)))
                        .collect(),
                ));
                in_table = true;
                continue;
            }
            paragraph.push(header.join(" | "));
        }

        if trimmed.is_empty() {
            flush_paragraph(&mut paragraph, &mut blocks);
            continue;
        }
        if let Some(cells) = markdown_table_cells(trimmed) {
            pending_table_header = Some(cells);
            continue;
        }

        let hashes = trimmed
            .chars()
            .take_while(|character| *character == '#')
            .count();
        if (1..=6).contains(&hashes) && trimmed.chars().nth(hashes).is_some_and(char::is_whitespace)
        {
            flush_paragraph(&mut paragraph, &mut blocks);
            let text = clean_markdown_inline(trimmed[hashes..].trim());
            let level = hashes as u8;
            if provider == CatalogProvider::CurseForge {
                blocks.push(DescriptionBlock::CenteredHeading(level, text));
            } else {
                blocks.push(DescriptionBlock::Heading(level, text));
            }
        } else if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(DescriptionBlock::Rule);
        } else if let Some(value) = trimmed
            .strip_prefix("> ")
            .or_else(|| trimmed.strip_prefix('>'))
        {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(DescriptionBlock::Quote(clean_markdown_inline(value.trim())));
        } else if let Some(value) = markdown_list_item(trimmed) {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(DescriptionBlock::ListItem(clean_markdown_inline(value)));
        } else {
            paragraph.push(trimmed.to_owned());
        }
    }

    if let Some(header) = pending_table_header.take() {
        paragraph.push(header.join(" | "));
    }
    flush_paragraph(&mut paragraph, &mut blocks);
    if !code.is_empty() {
        blocks.push(DescriptionBlock::Code(code.join("\n")));
    }
    blocks
}

fn parse_markdown_image_token(input: &str) -> Option<(usize, String, String, Option<String>)> {
    let linked = input.starts_with("[![");
    let marker_len = if linked {
        3
    } else if input.starts_with("![") {
        2
    } else {
        return None;
    };
    let tail = &input[marker_len..];
    let alt_end = tail.find("](")?;
    let after_alt = &tail[alt_end + 2..];
    let image_end = after_alt.find(')')?;
    let alt = decode_html_entities(tail[..alt_end].trim());
    let image_url = markdown_destination(&after_alt[..image_end]);
    let after_image = &after_alt[image_end + 1..];
    let consumed = marker_len + alt_end + 2 + image_end + 1;

    if linked {
        // Allow formatting whitespace/newlines between the inner image and
        // the outer link destination, which appears in hand-formatted READMEs.
        let trimmed_after_image = after_image.trim_start();
        let skipped_whitespace = after_image.len() - trimmed_after_image.len();
        let target_tail = trimmed_after_image.strip_prefix("](")?;
        let target_end = target_tail.find(')')?;
        let target = markdown_destination(&target_tail[..target_end]);
        Some((
            consumed + skipped_whitespace + 2 + target_end + 1,
            alt,
            image_url,
            Some(target),
        ))
    } else {
        Some((consumed, alt, image_url, None))
    }
}

fn markdown_destination(value: &str) -> String {
    let destination = value
        .trim()
        .trim_matches('<')
        .trim_matches('>')
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .trim_matches(|character| character == '"' || character == '\'')
        .to_owned();
    decode_html_entities(&destination)
}

fn markdown_table_cells(line: &str) -> Option<Vec<String>> {
    if !line.contains('|') {
        return None;
    }
    let trimmed = line.trim().trim_matches('|');
    let mut cells = Vec::with_capacity(trimmed.matches('|').count() + 1);
    cells.extend(trimmed.split('|').map(str::trim).map(str::to_owned));
    (cells.len() >= 2).then_some(cells)
}

fn is_markdown_table_separator(line: &str) -> bool {
    let Some(cells) = markdown_table_cells(line) else {
        return false;
    };
    cells.iter().all(|cell| {
        let separator = cell.trim().trim_matches(':');
        separator.len() >= 3 && separator.chars().all(|character| character == '-')
    })
}

fn rewrite_markdown_image_tokens(raw: &str, provider: CatalogProvider) -> String {
    let mut output = String::with_capacity(raw.len());
    let mut rest = raw;
    loop {
        let linked_start = rest.find("[![");
        let image_start = rest.find("![");
        let start = match (linked_start, image_start) {
            (Some(linked), Some(image)) => Some(linked.min(image)),
            (Some(linked), None) => Some(linked),
            (None, Some(image)) => Some(image),
            (None, None) => None,
        };
        let Some(start) = start else { break };
        let token_start = start;
        let marker_len = if rest[token_start..].starts_with("[![") {
            3
        } else {
            2
        };
        let Some((consumed, alt, raw_image_url, raw_target_url)) =
            parse_markdown_image_token(&rest[token_start..])
        else {
            output.push_str(&rest[..token_start + marker_len]);
            rest = &rest[token_start + marker_len..];
            continue;
        };

        output.push_str(&rest[..start]);
        let image = normalize_description_image_url(&raw_image_url, provider);
        let target = raw_target_url
            .as_deref()
            .and_then(|url| normalize_description_link_url(url, provider));
        match (image, target) {
            (Some(image_url), Some(target_url)) => {
                output.push_str("<a href=\"");
                output.push_str(&escape_html_attribute(&target_url));
                output.push_str("\"><img alt=\"");
                output.push_str(&escape_html_attribute(&alt));
                output.push_str("\" src=\"");
                output.push_str(&escape_html_attribute(&image_url));
                output.push_str("\"></a>");
            }
            (Some(image_url), None) => {
                output.push_str("<img alt=\"");
                output.push_str(&escape_html_attribute(&alt));
                output.push_str("\" src=\"");
                output.push_str(&escape_html_attribute(&image_url));
                output.push_str("\">");
            }
            (None, Some(target_url)) => {
                output.push_str("<a href=\"");
                output.push_str(&escape_html_attribute(&target_url));
                output.push_str("\">");
                output.push_str(&escape_html_attribute(&alt));
                output.push_str("</a>");
            }
            (None, None) => output.push_str(&escape_html_attribute(&alt)),
        }
        rest = &rest[start + consumed..];
    }
    output.push_str(rest);
    output
}

fn escape_html_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn markdown_list_item(line: &str) -> Option<&str> {
    for prefix in ["- ", "* ", "+ "] {
        if let Some(value) = line.strip_prefix(prefix) {
            return Some(value);
        }
    }
    let digits = line
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .count();
    if digits > 0 && line[digits..].starts_with(". ") {
        return Some(&line[digits + 2..]);
    }
    None
}

fn clean_markdown_inline(value: &str) -> String {
    // Keep emphasis, inline code and text links for the rich-text renderer,
    // but remove complete Markdown image constructs. In particular, consume
    // the OUTER link in [![badge](image)](target) as well; stripping only the
    // inner image would leave the visible artifacts "[](target)".
    let mut output = String::with_capacity(value.len());
    let mut rest = value;
    loop {
        let linked_start = rest.find("[![");
        let image_start = rest.find("![");
        let start = match (linked_start, image_start) {
            (Some(linked), Some(image)) => Some(linked.min(image)),
            (Some(linked), None) => Some(linked),
            (None, Some(image)) => Some(image),
            (None, None) => None,
        };
        let Some(start) = start else {
            output.push_str(rest);
            break;
        };
        output.push_str(&rest[..start]);
        if let Some((consumed, _, _, _)) = parse_markdown_image_token(&rest[start..]) {
            rest = &rest[start + consumed..];
            continue;
        }

        // Be forgiving with slightly malformed provider Markdown. Remove at
        // least the inner image token and, for a surrounding empty link, its
        // destination too, rather than exposing raw delimiter fragments.
        let image_tail = &rest[start + 2..];
        let Some(image_end) = image_tail.find(')') else {
            output.push_str(&rest[start..]);
            break;
        };
        let mut consumed = 2 + image_end + 1;
        if rest[start..].starts_with("[![") {
            let after_image = &rest[start + consumed..];
            if let Some(target_tail) = after_image.strip_prefix("](") {
                if let Some(target_end) = target_tail.find(')') {
                    consumed += 2 + target_end + 1;
                }
            }
        }
        rest = &rest[start + consumed..];
    }
    let normalized = normalize_description_text(output.trim());
    let mut collapsed = String::with_capacity(normalized.len());
    for word in normalized.split_whitespace() {
        if !collapsed.is_empty() {
            collapsed.push(' ');
        }
        collapsed.push_str(word);
    }
    collapsed
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct InlineStyle {
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) strike: bool,
    pub(super) code: bool,
}

#[derive(Clone)]
pub(super) struct InlineSpan {
    pub(super) text: String,
    pub(super) style: InlineStyle,
    pub(super) link: Option<String>,
}

fn append_inline_span(
    spans: &mut Vec<InlineSpan>,
    text: &str,
    style: &InlineStyle,
    link: Option<&str>,
) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.style == *style
        && last.link.as_deref() == link
    {
        last.text.push_str(text);
        return;
    }
    spans.push(InlineSpan {
        text: text.to_owned(),
        style: style.clone(),
        link: link.map(str::to_owned),
    });
}

pub(super) fn parse_inline_spans(text: &str, provider: CatalogProvider) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    let mut style = InlineStyle::default();
    let mut buffer = String::new();
    let mut cursor = 0usize;

    let flush = |buffer: &mut String, spans: &mut Vec<InlineSpan>, style: &InlineStyle| {
        append_inline_span(spans, buffer, style, None);
        buffer.clear();
    };

    while cursor < text.len() {
        let rest = &text[cursor..];

        // Markdown links, including links created from HTML <a href="...">.
        if rest.starts_with('[')
            && let Some(label_end) = rest.find("](")
            && let Some(url_end) = rest[label_end + 2..].find(')')
        {
            let label = &rest[1..label_end];
            let raw_url = rest[label_end + 2..label_end + 2 + url_end].trim();
            if let Some(url) = normalize_description_link_url(raw_url, provider) {
                flush(&mut buffer, &mut spans, &style);
                append_inline_span(&mut spans, label, &style, Some(&url));
                cursor += label_end + 2 + url_end + 1;
                continue;
            }
        }

        let mut consumed_marker = false;
        for (marker, flag) in [
            ("**", 0u8),
            ("__", 0u8),
            ("~~", 1u8),
            ("`", 2u8),
            ("*", 3u8),
            ("_", 3u8),
        ] {
            if !rest.starts_with(marker) {
                continue;
            }
            let is_open = match flag {
                0 => style.bold,
                1 => style.strike,
                2 => style.code,
                _ => style.italic,
            };
            let has_closing = rest[marker.len()..].contains(marker);
            if is_open || has_closing {
                flush(&mut buffer, &mut spans, &style);
                match flag {
                    0 => style.bold = !style.bold,
                    1 => style.strike = !style.strike,
                    2 => style.code = !style.code,
                    _ => style.italic = !style.italic,
                }
                cursor += marker.len();
                consumed_marker = true;
                break;
            }
        }
        if consumed_marker {
            continue;
        }

        let character = rest.chars().next().expect("cursor is within string");
        buffer.push(character);
        cursor += character.len_utf8();
    }
    flush(&mut buffer, &mut spans, &style);
    spans
}

fn escape_html_text(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len() + 8);
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn normalize_mixed_html_markdown(raw: &str) -> String {
    let lines = raw.lines().collect::<Vec<_>>();
    let mut output = Vec::with_capacity(lines.len());
    let mut in_fenced_code = false;
    let mut in_html_pre = false;
    let mut index = 0usize;

    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim();
        let lower_line = trimmed.to_ascii_lowercase();
        if in_html_pre {
            output.push(line.to_owned());
            if lower_line.contains("</pre") {
                in_html_pre = false;
            }
            index += 1;
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            if in_fenced_code {
                output.push("</pre>".to_owned());
                in_fenced_code = false;
            } else {
                output.push("<pre>".to_owned());
                in_fenced_code = true;
            }
            index += 1;
            continue;
        }
        if in_fenced_code {
            // Escape code as text before it enters the HTML tokenizer. The
            // tokenizer decodes entities after it has recognized the <pre>.
            output.push(escape_html_text(line));
            index += 1;
            continue;
        }
        if lower_line.contains("<pre") {
            output.push(line.to_owned());
            if !lower_line.contains("</pre") {
                in_html_pre = true;
            }
            index += 1;
            continue;
        }
        if trimmed.is_empty() {
            output.push(line.to_owned());
            index += 1;
            continue;
        }

        // Markdown tables can coexist with raw HTML screenshots in a single
        // Modrinth README. Convert those tables into the same row/cell tokens
        // consumed by the native HTML description renderer.
        if let Some(header) = markdown_table_cells(trimmed)
            && lines
                .get(index + 1)
                .is_some_and(|next| is_markdown_table_separator(next.trim()))
        {
            output.push("<table>".to_owned());
            output.push("<tr>".to_owned());
            for cell in header {
                output.push(format!("<th>{cell}</th>"));
            }
            output.push("</tr>".to_owned());
            index += 2;
            while index < lines.len() {
                let row_line = lines[index].trim();
                if row_line.is_empty() || !row_line.contains('|') {
                    break;
                }
                if let Some(cells) = markdown_table_cells(row_line) {
                    output.push("<tr>".to_owned());
                    for cell in cells {
                        output.push(format!("<td>{cell}</td>"));
                    }
                    output.push("</tr>".to_owned());
                    index += 1;
                } else {
                    break;
                }
            }
            output.push("</table>".to_owned());
            continue;
        }

        let heading_level = trimmed
            .chars()
            .take_while(|character| *character == '#')
            .count();
        if (1..=6).contains(&heading_level)
            && trimmed
                .chars()
                .nth(heading_level)
                .is_some_and(char::is_whitespace)
        {
            output.push(format!(
                "<h{heading_level}>{}</h{heading_level}>",
                trimmed[heading_level..].trim()
            ));
            index += 1;
            continue;
        }
        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            output.push("<hr>".to_owned());
            index += 1;
            continue;
        }
        if let Some(item) = markdown_list_item(trimmed) {
            output.push(format!("<li>{item}</li>"));
            index += 1;
            continue;
        }
        if let Some(quote) = trimmed
            .strip_prefix("> ")
            .or_else(|| trimmed.strip_prefix('>'))
        {
            output.push(format!("<blockquote>{}</blockquote>", quote.trim()));
            index += 1;
            continue;
        }
        // Preserve raw HTML lines only after trying Markdown block markers:
        // real READMEs often mix `## Heading <em>...</em>` or `- <b>label</b>`.
        output.push(line.to_owned());
        index += 1;
    }

    if in_fenced_code {
        output.push("</pre>".to_owned());
    }
    output.join("\n")
}

fn parse_html_description(raw: &str, provider: CatalogProvider) -> Vec<DescriptionBlock> {
    let decoded_markup = if !raw.contains('<') && raw.contains("&lt;") {
        decode_html_entities(raw)
    } else {
        raw.to_owned()
    };
    // Provider bodies are not always a single format: Modrinth Readmes can
    // combine Markdown headings/lists with raw HTML images, while CurseForge
    // bodies sometimes combine HTML wrappers and Markdown badge syntax. Normalize
    // those Markdown block markers before the shared HTML tokenizer runs.
    let mixed_markup = normalize_mixed_html_markdown(&decoded_markup);
    let rewritten_markup = rewrite_markdown_image_tokens(&mixed_markup, provider);
    let mut blocks = Vec::new();
    let mut current = String::new();
    let mut current_kind = "p".to_owned();
    let mut rest = rewritten_markup.as_str();
    let mut skip_tag: Option<String> = None;
    // (target URL, anchor has contained an image, text start offset)
    let mut active_link: Option<(String, bool, usize)> = None;
    let mut open_tags: Vec<(String, bool)> = Vec::new();
    let mut table_row: Option<Vec<String>> = None;
    let mut in_table = false;
    let mut in_table_cell = false;

    let is_centered = |tags: &[(String, bool)]| tags.last().is_some_and(|(_, centered)| *centered);
    let flush =
        |current: &mut String, kind: &str, centered: bool, blocks: &mut Vec<DescriptionBlock>| {
            let text = normalize_description_text(current.trim());
            if !text.trim().is_empty() {
                let block = if let Some(level) = kind
                    .strip_prefix('h')
                    .and_then(|value| value.parse::<u8>().ok())
                {
                    if centered {
                        DescriptionBlock::CenteredHeading(level.clamp(1, 6), text)
                    } else {
                        DescriptionBlock::Heading(level.clamp(1, 6), text)
                    }
                } else if kind == "li" {
                    DescriptionBlock::ListItem(text)
                } else if matches!(kind, "summary" | "dt") {
                    DescriptionBlock::Heading(4, text)
                } else if kind == "dd" || kind == "figcaption" {
                    DescriptionBlock::Paragraph(text)
                } else if kind == "blockquote" {
                    DescriptionBlock::Quote(text)
                } else if kind == "pre" {
                    DescriptionBlock::Code(text)
                } else if centered {
                    DescriptionBlock::CenteredParagraph(text)
                } else {
                    DescriptionBlock::Paragraph(text)
                };
                blocks.push(block);
            }
            current.clear();
        };

    while !rest.is_empty() {
        let Some(tag_start) = rest.find('<') else {
            if skip_tag.is_none() {
                current.push_str(rest);
            }
            break;
        };
        if skip_tag.is_none() {
            current.push_str(&rest[..tag_start]);
        }
        rest = &rest[tag_start..];
        let Some(tag_end) = rest.find('>') else { break };
        let raw_tag = &rest[1..tag_end];
        let token = raw_tag.trim();
        let closing = token.starts_with('/');
        let name = token
            .trim_start_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .trim_end_matches('/')
            .to_ascii_lowercase();
        rest = &rest[tag_end + 1..];
        if name.is_empty() {
            continue;
        }

        if name == "script" || name == "style" || name == "noscript" {
            if closing {
                skip_tag = None;
            } else {
                skip_tag = Some(name);
            }
            continue;
        }
        if skip_tag.is_some() {
            continue;
        }

        // Tables are kept as rows/cells instead of flattening all cell text into
        // one long paragraph. This preserves the basic structure of provider docs.
        if name == "table" {
            if closing {
                if let Some(cells) = table_row.take() {
                    if !cells.is_empty() {
                        blocks.push(DescriptionBlock::TableRow(cells));
                    }
                }
                in_table = false;
                in_table_cell = false;
                current.clear();
                current_kind = "p".into();
            } else {
                flush(
                    &mut current,
                    &current_kind,
                    is_centered(&open_tags),
                    &mut blocks,
                );
                in_table = true;
                table_row = None;
                in_table_cell = false;
            }
            continue;
        }
        if in_table && name == "tr" {
            if closing {
                if in_table_cell {
                    let cell = normalize_description_text(current.trim());
                    if !cell.is_empty() {
                        table_row.get_or_insert_with(Vec::new).push(cell);
                    }
                    current.clear();
                    in_table_cell = false;
                }
                if let Some(cells) = table_row.take() {
                    if !cells.is_empty() {
                        blocks.push(DescriptionBlock::TableRow(cells));
                    }
                }
            } else {
                table_row = Some(Vec::new());
                current.clear();
                in_table_cell = false;
            }
            continue;
        }
        if in_table && (name == "td" || name == "th") {
            if closing {
                if name == "th" {
                    current.push_str("**");
                }
                let cell = normalize_description_text(current.trim());
                if !cell.is_empty() {
                    table_row.get_or_insert_with(Vec::new).push(cell);
                }
                current.clear();
                in_table_cell = false;
            } else {
                if in_table_cell {
                    let cell = normalize_description_text(current.trim());
                    if !cell.is_empty() {
                        table_row.get_or_insert_with(Vec::new).push(cell);
                    }
                    current.clear();
                }
                if name == "th" {
                    current.push_str("**");
                }
                in_table_cell = true;
            }
            continue;
        }
        if in_table && !in_table_cell {
            continue;
        }

        if name == "img" && !closing {
            // An image wrapped in <a> is a linked badge/image, not an empty
            // Markdown link. This prevents the visible `[ ](url)` artifacts
            // that appeared when the image host was not allow-listed.
            let link_state = active_link
                .as_ref()
                .map(|(url, had_image, text_start)| (url.clone(), *had_image, *text_start));
            let link_target = link_state.as_ref().map(|(url, _, _)| url.clone());
            if let Some((url, had_image, text_start)) = link_state {
                if !had_image {
                    let anchor_text = current.get(text_start + 1..).unwrap_or_default();
                    if anchor_text.trim().is_empty() {
                        // Anchors around images often contain formatting
                        // whitespace/newlines. Remove the temporary opening
                        // Markdown bracket and that whitespace altogether.
                        current.truncate(text_start);
                    } else {
                        current.push_str("](");
                        current.push_str(&url);
                        current.push(')');
                    }
                }
                if let Some((_, contains_image, _)) = active_link.as_mut() {
                    *contains_image = true;
                }
            }
            let image_label = html_attribute_value(raw_tag, "alt")
                .or_else(|| html_attribute_value(raw_tag, "title"))
                .map(|value| value.trim_start_matches("Image:").trim().to_owned())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "Open link".to_owned());
            let normalized_image = html_image_source(raw_tag)
                .and_then(|raw_url| normalize_description_image_url(&raw_url, provider));
            if let Some(url) = normalized_image {
                flush(
                    &mut current,
                    &current_kind,
                    is_centered(&open_tags),
                    &mut blocks,
                );
                if let Some(target_url) = link_target.clone() {
                    if is_badge_image_url(&url)
                        || is_svg_image_url(&url)
                        || is_description_badge_target_url(&target_url)
                        || is_description_badge_label(&image_label)
                    {
                        blocks.push(DescriptionBlock::BadgeLink {
                            image_url: url,
                            target_url,
                            label: image_label,
                        });
                    } else {
                        blocks.push(DescriptionBlock::ImageLink {
                            image_url: url,
                            target_url,
                        });
                    }
                } else if is_badge_image_url(&url) || is_description_badge_label(&image_label) {
                    blocks.push(DescriptionBlock::BadgeImage {
                        image_url: url,
                        label: image_label,
                    });
                } else if is_svg_image_url(&url) {
                    // Tiny SVG dividers/logos cannot be raster-decoded by the
                    // bundled image crate; keep their document separation.
                    blocks.push(DescriptionBlock::Rule);
                } else {
                    blocks.push(DescriptionBlock::Image(url));
                }
            } else if link_target.is_some() {
                // If an upstream host is unsupported or an image URL is
                // malformed, retain a readable linked label instead of
                // dropping the anchor or leaking Markdown brackets.
                if let Some((_, contains_image, _)) = active_link.as_mut() {
                    *contains_image = false;
                }
                if let Some((_, _, text_start)) = active_link.as_ref() {
                    current.truncate(*text_start);
                    current.push('[');
                    current.push_str(&image_label);
                }
            }
            continue;
        }

        if name == "br" {
            current.push('\n');
            continue;
        }
        if name == "hr" && !closing {
            flush(
                &mut current,
                &current_kind,
                is_centered(&open_tags),
                &mut blocks,
            );
            blocks.push(DescriptionBlock::Rule);
            continue;
        }

        match name.as_str() {
            "strong" | "b" if !closing => current.push_str("**"),
            "strong" | "b" if closing => current.push_str("**"),
            "em" | "i" if !closing => current.push('*'),
            "em" | "i" if closing => current.push('*'),
            "del" | "s" | "strike" if !closing => current.push_str("~~"),
            "del" | "s" | "strike" if closing => current.push_str("~~"),
            "code" if current_kind != "pre" => current.push('`'),
            "a" if !closing => {
                active_link = html_attribute_value(raw_tag, "href")
                    .and_then(|value| normalize_description_link_url(&value, provider))
                    .map(|url| {
                        let text_start = current.len();
                        current.push('[');
                        (url, false, text_start)
                    });
            }
            "a" if closing => {
                if let Some((url, contains_image, _)) = active_link.take() {
                    if !contains_image {
                        current.push_str("](");
                        current.push_str(&url);
                        current.push(')');
                    }
                }
            }
            _ => {}
        }

        let block_kind = matches!(
            name.as_str(),
            "p" | "div"
                | "center"
                | "section"
                | "article"
                | "figure"
                | "details"
                | "summary"
                | "dt"
                | "dd"
                | "figcaption"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "li"
                | "blockquote"
                | "pre"
        );
        if block_kind && !in_table_cell {
            if closing {
                if current_kind == "li" && name != "li" {
                    // Keep nested paragraph/div markup inside a list item.
                } else {
                    flush(
                        &mut current,
                        &current_kind,
                        is_centered(&open_tags),
                        &mut blocks,
                    );
                    current_kind = "p".into();
                }
            } else if current_kind == "li" && name != "li" {
                // CurseForge commonly nests <p>/<div> in <li>; retain the list item.
            } else {
                flush(
                    &mut current,
                    &current_kind,
                    is_centered(&open_tags),
                    &mut blocks,
                );
                current_kind = name.clone();
            }
        }

        // Track inherited text alignment through wrapper elements. Closing a
        // parent removes its own and any malformed/unclosed child entries.
        if closing {
            if let Some(position) = open_tags.iter().rposition(|(tag, _)| tag == &name) {
                open_tags.truncate(position);
            }
        } else if !is_void_html_tag(&name) {
            let inherited_center = is_centered(&open_tags);
            open_tags.push((
                name.clone(),
                inherited_center || name == "center" || html_tag_is_centered(raw_tag),
            ));
        }
    }

    if in_table_cell {
        let cell = normalize_description_text(current.trim());
        if !cell.is_empty() {
            table_row.get_or_insert_with(Vec::new).push(cell);
        }
        current.clear();
    }
    if let Some(cells) = table_row.take() {
        if !cells.is_empty() {
            blocks.push(DescriptionBlock::TableRow(cells));
        }
    }
    flush(
        &mut current,
        &current_kind,
        is_centered(&open_tags),
        &mut blocks,
    );
    blocks
}

fn is_void_html_tag(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn html_tag_is_centered(raw_tag: &str) -> bool {
    if html_attribute_value(raw_tag, "align")
        .is_some_and(|value| value.eq_ignore_ascii_case("center"))
    {
        return true;
    }
    if html_attribute_value(raw_tag, "style").is_some_and(|style| {
        style.split(';').any(|declaration| {
            declaration
                .trim()
                .to_ascii_lowercase()
                .replace(' ', "")
                .starts_with("text-align:center")
        })
    }) {
        return true;
    }
    html_attribute_value(raw_tag, "class").is_some_and(|classes| {
        classes
            .split_whitespace()
            .any(|class_name| matches!(class_name, "text-center" | "align-center" | "centered"))
    })
}

fn normalize_description_text(value: &str) -> String {
    let mut text = decode_html_entities(value);
    // egui's default fonts do not contain colorful emoji glyphs. Use legible
    // monochrome symbols instead of rendering tofu squares in section headings.
    for (emoji, symbol) in [
        ("🎬", "▶"),
        ("🛠️", "⚒"),
        ("🛠", "⚒"),
        ("✨", "✦"),
        ("🔄", "↻"),
        ("⚙️", "⚙"),
        ("⚙", "⚙"),
        ("🎮", "▣"),
        ("📦", "▣"),
        ("🧰", "⚒"),
        ("💡", "✦"),
        ("🔧", "⚒"),
        ("🎯", "◎"),
        ("🧪", "⚗"),
        ("🧱", "▦"),
        ("🚀", "➤"),
        ("📖", "▤"),
        ("🖼️", "▧"),
    ] {
        text = text.replace(emoji, symbol);
    }
    text.replace('\u{fe0f}', "").trim().to_owned()
}

fn normalize_description_link_url(url: &str, provider: CatalogProvider) -> Option<String> {
    let raw = url.trim();
    let normalized = if raw.starts_with("//") {
        format!("https:{raw}")
    } else if raw.starts_with('/') && provider == CatalogProvider::CurseForge {
        format!("https://www.curseforge.com{raw}")
    } else if let Some(rest) = raw.strip_prefix("http://") {
        format!("https://{rest}")
    } else {
        raw.to_owned()
    };
    let parsed = reqwest::Url::parse(&normalized).ok()?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    Some(normalized)
}

pub(crate) fn normalize_description_image_url(
    url: &str,
    _provider: CatalogProvider,
) -> Option<String> {
    let raw = url.trim();
    let normalized = if raw.starts_with("//") {
        format!("https:{raw}")
    } else if let Some(rest) = raw.strip_prefix("http://") {
        // Upgrade legacy HTTP description links to HTTPS before fetching.
        format!("https://{rest}")
    } else {
        raw.to_owned()
    };
    crate::catalog_images::catalog_image_url_allowed(&normalized).then_some(normalized)
}

pub(super) fn is_svg_image_url(url: &str) -> bool {
    let path = url.to_ascii_lowercase();
    path.split(|character| character == '?' || character == '#')
        .next()
        .unwrap_or_default()
        .ends_with(".svg")
}

fn is_badge_image_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    matches!(
        parsed.host_str(),
        Some("img.shields.io" | "shields.io" | "badge.fury.io")
    ) || parsed.path().to_ascii_lowercase().contains("/badge/")
}

fn is_description_badge_target_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    parsed.path().split('/').any(|segment| {
        matches!(
            segment.to_ascii_lowercase().as_str(),
            "files" | "wiki" | "issues"
        )
    })
}

fn is_description_badge_label(label: &str) -> bool {
    let lower = label
        .trim()
        .trim_start_matches("Image:")
        .trim()
        .to_ascii_lowercase();
    lower == "download"
        || lower.contains("read the guide")
        || lower.contains("report an issue")
        || lower.contains("support")
        || lower.contains("discord")
        || lower.contains("chat with us")
        || lower.starts_with("available for ")
}

fn html_image_source(tag: &str) -> Option<String> {
    // Prefer explicit original/full-size attributes when a provider exposes them.
    for attribute in ["data-original", "data-full", "data-zoom-image"] {
        if let Some(value) = html_attribute_value(tag, attribute) {
            let value = value.trim();
            if !value.is_empty() && !value.starts_with("data:image/") {
                return Some(value.to_owned());
            }
        }
    }

    // Responsive CurseForge markup commonly lists a thumbnail first and the
    // full-size screenshot later. Select the largest declared srcset candidate.
    for attribute in ["data-srcset", "srcset"] {
        if let Some(srcset) = html_attribute_value(tag, attribute) {
            let mut best: Option<(f64, String)> = None;
            for candidate in srcset.split(',') {
                let mut pieces = candidate.split_whitespace();
                let Some(url) = pieces.next() else { continue };
                if url.is_empty() || url.starts_with("data:image/") {
                    continue;
                }
                let descriptor = pieces.next().unwrap_or("1x");
                let score = descriptor
                    .trim_end_matches(|character: char| character.is_ascii_alphabetic())
                    .parse::<f64>()
                    .unwrap_or(1.0);
                if best
                    .as_ref()
                    .is_none_or(|(best_score, _)| score > *best_score)
                {
                    best = Some((score, decode_html_entities(url)));
                }
            }
            if let Some((_, url)) = best {
                return Some(url);
            }
        }
    }

    for attribute in ["data-src", "data-lazy-src", "src"] {
        if let Some(value) = html_attribute_value(tag, attribute) {
            let value = value.trim();
            if !value.is_empty() && !value.starts_with("data:image/") {
                return Some(value.to_owned());
            }
        }
    }
    None
}

fn html_attribute_value(tag: &str, attribute: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let attribute_bytes = attribute.as_bytes();
    let mut search_from = 0usize;

    while search_from + attribute_bytes.len() <= bytes.len() {
        let relative = lower[search_from..].find(attribute)?;
        let start = search_from + relative;
        let end_name = start + attribute_bytes.len();
        let before_is_boundary = start == 0 || bytes[start - 1].is_ascii_whitespace();
        let after_is_boundary = end_name >= bytes.len()
            || bytes[end_name].is_ascii_whitespace()
            || bytes[end_name] == b'=';
        if before_is_boundary && after_is_boundary {
            let mut cursor = end_name;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < bytes.len() && bytes[cursor] == b'=' {
                cursor += 1;
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if cursor >= bytes.len() {
                    return None;
                }
                let quote = bytes[cursor];
                if quote == b'\'' || quote == b'"' {
                    cursor += 1;
                    let value_start = cursor;
                    while cursor < bytes.len() && bytes[cursor] != quote {
                        cursor += 1;
                    }
                    if cursor > value_start {
                        return Some(decode_html_entities(&tag[value_start..cursor]));
                    }
                    return None;
                }
                let value_start = cursor;
                while cursor < bytes.len()
                    && !bytes[cursor].is_ascii_whitespace()
                    && bytes[cursor] != b'>'
                {
                    cursor += 1;
                }
                if cursor > value_start {
                    return Some(decode_html_entities(&tag[value_start..cursor]));
                }
                return None;
            }
        }
        search_from = end_name;
    }
    None
}

fn decode_html_entities(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find('&') {
        output.push_str(&rest[..start]);
        rest = &rest[start + 1..];
        let Some(end) = rest.find(';') else {
            output.push('&');
            output.push_str(rest);
            return output;
        };
        let entity = &rest[..end];
        let decoded = match entity {
            "nbsp" => Some(' '),
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "rsquo" => Some('’'),
            "lsquo" => Some('‘'),
            "rdquo" => Some('”'),
            "ldquo" => Some('“'),
            "mdash" => Some('—'),
            "ndash" => Some('–'),
            "hellip" => Some('…'),
            "bull" => Some('•'),
            "times" => Some('×'),
            "copy" => Some('©'),
            "reg" => Some('®'),
            "trade" => Some('™'),
            "rarr" => Some('→'),
            "larr" => Some('←'),
            "raquo" => Some('»'),
            "laquo" => Some('«'),
            _ => {
                if let Some(hex) = entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(decimal) = entity.strip_prefix('#') {
                    decimal.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    None
                }
            }
        };
        if let Some(character) = decoded {
            output.push(character);
        } else {
            output.push('&');
            output.push_str(entity);
            output.push(';');
        }
        rest = &rest[end + 1..];
    }
    output.push_str(rest);
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_description_keeps_headings_paragraphs_and_lists() {
        let blocks = parse_description_blocks(
            "# Overview\n\nA readable paragraph.\n\n- First item\n- Second item",
            CatalogProvider::Modrinth,
        );
        assert!(blocks.iter().any(
            |block| matches!(block, DescriptionBlock::Heading(1, text) if text == "Overview")
        ));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::Paragraph(text) if text == "A readable paragraph.")));
        assert_eq!(
            blocks
                .iter()
                .filter(|block| matches!(block, DescriptionBlock::ListItem(_)))
                .count(),
            2
        );
    }

    #[test]
    fn inline_description_keeps_bold_italic_code_and_links() {
        let spans = parse_inline_spans(
            "**Bold text** and *italic text* with `code` and [a link](https://example.com/page)",
            CatalogProvider::Modrinth,
        );
        assert!(
            spans
                .iter()
                .any(|span| span.text == "Bold text" && span.style.bold)
        );
        assert!(
            spans
                .iter()
                .any(|span| span.text == "italic text" && span.style.italic)
        );
        assert!(
            spans
                .iter()
                .any(|span| span.text == "code" && span.style.code)
        );
        assert!(spans.iter().any(|span| span.text == "a link"
            && span.link.as_deref() == Some("https://example.com/page")));
    }

    #[test]
    fn html_inline_tags_are_preserved_for_rich_rendering() {
        let blocks = parse_description_blocks(
            r#"<p><strong>Important</strong> and <em>emphasized</em> <a href="/minecraft/mc-mods/example">project page</a></p>"#,
            CatalogProvider::CurseForge,
        );
        assert!(blocks.iter().any(|block| matches!(
            block,
            DescriptionBlock::Paragraph(text)
                if text.contains("**Important**")
                    && text.contains("*emphasized*")
                    && text.contains("[project page](https://www.curseforge.com/minecraft/mc-mods/example)")
        )));
    }

    #[test]
    fn curseforge_markdown_keeps_centered_headings_images_badges_and_tables() {
        let blocks = parse_description_blocks(
            "![Image: Banner](https://cdn.modrinth.com/data/cached_images/banner.png)\n\n[![Download](https://img.shields.io/badge/Download-Releases-blue.svg)](https://www.curseforge.com/minecraft/mc-mods/example/files)\n\n## 🎬 Put your hands to work.\n\n> Animated workstation scenes.\n\n![Image: Animated transition](https://raw.githubusercontent.com/dcvke/cinematic-media/main/showcase-three-scenes.gif)\n\n![Image: Diamond divider](https://dcvke.github.io/cinematic-media/section-divider-diamond-pixel-plain.png)\n\nActivity | Supported blocks\n--- | ---\nCrafting and smelting | Crafting table, furnace",
            CatalogProvider::CurseForge,
        );
        assert!(
            matches!(blocks.first(), Some(DescriptionBlock::Image(url)) if url.ends_with("banner.png"))
        );
        assert!(blocks.iter().any(
            |block| matches!(block, DescriptionBlock::Image(url) if url.ends_with("banner.png"))
        ));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::Image(url) if url.ends_with("showcase-three-scenes.gif"))));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::Image(url) if url.ends_with("section-divider-diamond-pixel-plain.png"))));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::BadgeLink { label, target_url, .. } if label == "Download" && target_url.ends_with("/files"))));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::Heading(2, text) if text == "▶ Put your hands to work.")));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::TableRow(cells) if cells.len() == 2 && cells[0] == "**Activity**" && cells[1] == "**Supported blocks**")));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::TableRow(cells) if cells.len() == 2 && cells[0] == "Crafting and smelting" && cells[1] == "Crafting table, furnace")));
        assert!(!blocks.iter().any(|block| matches!(block, DescriptionBlock::Paragraph(text) if text.contains("](") || text == "[")));
    }

    #[test]
    fn unlinked_badge_images_are_compact_badge_blocks() {
        let blocks = parse_description_blocks(
            "![Support the mod](https://cdn.modrinth.com/data/example/images/support.png)\n\n![Available for Fabric](https://cdn.modrinth.com/data/example/images/fabric.png)",
            CatalogProvider::Modrinth,
        );
        assert_eq!(
            blocks
                .iter()
                .filter(|block| matches!(block, DescriptionBlock::BadgeImage { .. }))
                .count(),
            2,
        );
    }

    #[test]
    fn mixed_html_and_markdown_image_tokens_become_real_image_blocks() {
        let blocks = parse_description_blocks(
            "<div align=\"center\">\n[![Guide](https://img.shields.io/badge/Read-the_guide-blue.svg)](https://github.com/example/wiki)\n![Banner](https://cdn.modrinth.com/data/example/images/banner.png)\n</div>",
            CatalogProvider::CurseForge,
        );
        assert!(blocks.iter().any(
            |block| matches!(block, DescriptionBlock::BadgeLink { label, .. } if label == "Guide")
        ));
        assert!(blocks.iter().any(
            |block| matches!(block, DescriptionBlock::Image(url) if url.ends_with("banner.png"))
        ));
        assert!(!blocks.iter().any(|block| matches!(block, DescriptionBlock::Paragraph(text) if text.contains("](") || text == "[")));
    }

    #[test]
    fn modrinth_markdown_can_render_external_badges_and_github_images() {
        let blocks = parse_description_blocks(
            "[![Discord](https://img.shields.io/badge/Chat-Discord-blue.svg)](https://discord.gg/example)\n\n![Demo](https://raw.githubusercontent.com/example/project/main/demo.gif)",
            CatalogProvider::Modrinth,
        );
        assert!(blocks.iter().any(
            |block| matches!(block, DescriptionBlock::BadgeLink { label, .. } if label == "Discord")
        ));
        assert!(blocks.iter().any(
            |block| matches!(block, DescriptionBlock::Image(url) if url.ends_with("demo.gif"))
        ));
    }

    #[test]
    fn whitespace_wrapped_html_images_do_not_leave_empty_markdown_links() {
        let blocks = parse_description_blocks(
            r#"<div><a href="https://www.curseforge.com/minecraft/mc-mods/example/files">
                <img alt="Download" src="https://img.shields.io/badge/Download-Releases-blue.svg">
            </a></div>"#,
            CatalogProvider::CurseForge,
        );
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::BadgeLink { label, .. } if label == "Download")));
        assert!(!blocks.iter().any(|block| matches!(block, DescriptionBlock::Paragraph(text) if text.contains("[](") || text.contains("]("))));

        let cleaned = clean_markdown_inline(
            "Read this [![Guide](https://img.shields.io/guide.svg)](https://github.com/example/wiki) first.",
        );
        assert_eq!(cleaned, "Read this first.");
    }

    #[test]
    fn html_image_only_links_render_as_badges_without_raw_markdown_tokens() {
        let blocks = parse_description_blocks(
            r#"<div><a href="https://www.curseforge.com/minecraft/mc-mods/example/files"><img alt="Download" src="https://img.shields.io/badge/Download-Releases-blue"></a> <a href="https://github.com/example/wiki"><img alt="Guide" src="https://img.shields.io/badge/Read-the_guide-blue"></a></div>"#,
            CatalogProvider::CurseForge,
        );
        assert_eq!(
            blocks
                .iter()
                .filter(|block| matches!(block, DescriptionBlock::BadgeLink { .. }))
                .count(),
            2
        );
        assert!(!blocks.iter().any(|block| matches!(block, DescriptionBlock::Paragraph(text) if text.contains('[') || text.contains("]("))));
    }

    #[test]
    fn centered_html_headings_and_emoji_fallback_are_preserved() {
        let blocks = parse_description_blocks(
            "<div align=\"center\"><h2>🎬 Put your hands to work.</h2><p>Centered intro.</p></div>",
            CatalogProvider::CurseForge,
        );
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::CenteredHeading(2, text) if text == "▶ Put your hands to work.")));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::CenteredParagraph(text) if text == "Centered intro.")));
    }

    #[test]
    fn html_tables_keep_rows_and_cells_separate() {
        let blocks = parse_description_blocks(
            "<table><tr><th>Activity</th><th>Supported blocks</th></tr><tr><td>Crafting</td><td>Crafting table</td></tr></table>",
            CatalogProvider::CurseForge,
        );
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::TableRow(cells) if cells.len() == 2 && cells[0] == "**Activity**" && cells[1] == "**Supported blocks**")));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::TableRow(cells) if cells.len() == 2 && cells[0] == "Crafting" && cells[1] == "Crafting table")));
    }

    #[test]
    fn modrinth_standalone_html_image_is_parsed_as_an_image_block() {
        let blocks = parse_description_blocks(
            r#"<img src="https://cdn.modrinth.com/data/AbCdEf/images/banner.png" width="550"><br>"#,
            CatalogProvider::Modrinth,
        );
        assert!(
            matches!(blocks.first(), Some(DescriptionBlock::Image(url)) if url.ends_with("banner.png"))
        );
        assert!(!blocks.iter().any(|block| matches!(block, DescriptionBlock::Paragraph(text) if text.contains("<img") || text.contains("<br"))));
    }

    #[test]
    fn mixed_modrinth_html_and_markdown_keeps_headings_lists_and_images() {
        let blocks = parse_description_blocks(
            "# About\n<p>Intro paragraph.</p>\n<img src=\"https://cdn.modrinth.com/data/AbCdEf/images/banner.png\"><br>\n## Installation\n- Put the file in shaderpacks.",
            CatalogProvider::Modrinth,
        );
        assert!(
            blocks.iter().any(
                |block| matches!(block, DescriptionBlock::Heading(1, text) if text == "About")
            )
        );
        assert!(blocks.iter().any(
            |block| matches!(block, DescriptionBlock::Image(url) if url.ends_with("banner.png"))
        ));
        assert!(blocks.iter().any(
            |block| matches!(block, DescriptionBlock::Heading(2, text) if text == "Installation")
        ));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::ListItem(text) if text == "Put the file in shaderpacks.")));
    }

    #[test]
    fn mixed_markdown_blocks_keep_inline_html_formatting() {
        let blocks = parse_description_blocks(
            "## Installation <em>Notes</em>\n- Put <strong>the file</strong> in shaderpacks.",
            CatalogProvider::Modrinth,
        );
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::Heading(2, text) if text.contains("Installation") && text.contains("*Notes*"))));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::ListItem(text) if text.contains("**the file**"))));
    }

    #[test]
    fn escaped_modrinth_inline_html_is_decoded_before_parsing() {
        let blocks = parse_description_blocks(
            "&lt;p&gt;A &lt;strong&gt;bold&lt;/strong&gt; description.&lt;/p&gt;",
            CatalogProvider::Modrinth,
        );
        assert!(blocks.iter().any(|block| matches!(
            block,
            DescriptionBlock::Paragraph(text) if text == "A **bold** description."
        )));
    }

    #[test]
    fn semantic_html_wrappers_keep_centered_headings_and_definition_terms() {
        let blocks = parse_description_blocks(
            "<section align=\"center\"><h2>Overview</h2></section><dl><dt>Compatibility</dt><dd>Fabric and Forge.</dd></dl>",
            CatalogProvider::Modrinth,
        );
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::CenteredHeading(2, text) if text == "Overview")));
        assert!(blocks.iter().any(
            |block| matches!(block, DescriptionBlock::Heading(4, text) if text == "Compatibility")
        ));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::Paragraph(text) if text == "Fabric and Forge.")));
    }

    #[test]
    fn curseforge_responsive_images_choose_the_largest_srcset_candidate() {
        let blocks = parse_description_blocks(
            r#"<img src="https://media.forgecdn.net/thumb-small.png" srcset="https://media.forgecdn.net/thumb-medium.png 640w, https://media.forgecdn.net/banner-full.png 1600w">"#,
            CatalogProvider::CurseForge,
        );
        assert!(blocks.iter().any(|block| matches!(
            block,
            DescriptionBlock::Image(url) if url.ends_with("banner-full.png")
        )));
    }

    #[test]
    fn curseforge_headings_only_center_when_markup_requests_it() {
        let blocks = parse_description_blocks(
            "<h2>About</h2><div style=\"text-align: center;\"><h2>Showcase</h2></div><figure><img src=\"https://media.forgecdn.net/files/banner.png\"><figcaption>Gameplay preview</figcaption></figure>",
            CatalogProvider::CurseForge,
        );
        assert!(
            blocks.iter().any(
                |block| matches!(block, DescriptionBlock::Heading(2, text) if text == "About")
            )
        );
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::CenteredHeading(2, text) if text == "Showcase")));
        assert!(blocks.iter().any(
            |block| matches!(block, DescriptionBlock::Image(url) if url.ends_with("banner.png"))
        ));
        assert!(blocks.iter().any(
            |block| matches!(block, DescriptionBlock::Paragraph(text) if text == "Gameplay preview")
        ));
    }

    #[test]
    fn curseforge_relative_markdown_links_are_resolved_against_curseforge() {
        let spans = parse_inline_spans(
            "[Project files](/minecraft/mc-mods/example/files)",
            CatalogProvider::CurseForge,
        );
        assert!(spans.iter().any(|span| {
            span.text == "Project files"
                && span.link.as_deref()
                    == Some("https://www.curseforge.com/minecraft/mc-mods/example/files")
        }));
    }

    #[test]
    fn html_description_keeps_headings_and_list_items_without_tags() {
        let blocks = parse_description_blocks(
            "<h2>Install</h2><p>Place the jar in mods.</p><ul><li>Restart</li></ul>",
            CatalogProvider::CurseForge,
        );
        assert!(
            blocks.iter().any(
                |block| matches!(block, DescriptionBlock::Heading(2, text) if text == "Install")
            )
        );
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::Paragraph(text) if text == "Place the jar in mods.")));
        assert!(
            blocks.iter().any(
                |block| matches!(block, DescriptionBlock::ListItem(text) if text == "Restart")
            )
        );
    }

    #[test]
    fn escaped_curseforge_html_is_decoded_before_block_parsing() {
        let blocks = parse_description_blocks(
            "&lt;h2&gt;Setup&lt;/h2&gt;&lt;p&gt;First paragraph.&lt;/p&gt;&lt;p&gt;Second paragraph.&lt;/p&gt;",
            CatalogProvider::CurseForge,
        );
        assert!(
            blocks.iter().any(
                |block| matches!(block, DescriptionBlock::Heading(2, text) if text == "Setup")
            )
        );
        assert_eq!(
            blocks
                .iter()
                .filter(|block| matches!(block, DescriptionBlock::Paragraph(_)))
                .count(),
            2,
        );
    }

    #[test]
    fn description_images_remain_in_source_order_without_caption_text() {
        let markdown = parse_description_blocks(
            "Before image.\n\n![image name](https://cdn.modrinth.com/data/test/images/demo.gif)\n\nAfter image.",
            CatalogProvider::Modrinth,
        );
        assert!(
            matches!(markdown.first(), Some(DescriptionBlock::Paragraph(text)) if text == "Before image.")
        );
        assert!(
            matches!(markdown.get(1), Some(DescriptionBlock::Image(url)) if url.ends_with("demo.gif"))
        );
        assert!(
            matches!(markdown.get(2), Some(DescriptionBlock::Paragraph(text)) if text == "After image.")
        );

        let html = parse_description_blocks(
            "<p>Before</p><figure><img alt=\"not rendered\" src=\"data:image/gif;base64,AA==\" data-src=\"http://media.forgecdn.net/files/demo.gif\"></figure><p>After</p>",
            CatalogProvider::CurseForge,
        );
        assert!(
            matches!(html.get(1), Some(DescriptionBlock::Image(url)) if url.starts_with("https://media.forgecdn.net/"))
        );
        assert!(!html.iter().any(|block| matches!(block, DescriptionBlock::Paragraph(text) if text.contains("not rendered"))));

        let srcset = parse_description_blocks(
            "<img srcset=\"https://media.forgecdn.net/images/a.gif 1x, https://media.forgecdn.net/images/a-large.gif 2x\">",
            CatalogProvider::CurseForge,
        );
        assert!(
            matches!(srcset.first(), Some(DescriptionBlock::Image(url)) if url.ends_with("a-large.gif"))
        );
    }
}
