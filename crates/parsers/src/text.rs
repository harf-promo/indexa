use crate::types::{
    split_char_budget, Chunk, ChunkParams, Extracted, Parser, TextEncoding, MAX_CHUNK_CHARS,
};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser as MdParser, Tag, TagEnd};
use std::path::Path;

/// Read a text file, transcoding to UTF-8 per `encoding` (1.3 — borrowed from ripgrep's
/// `--encoding auto`). `Utf8Strict` is the old exact behavior (`read_to_string`, errors on
/// invalid UTF-8). `Auto` reads raw bytes and calls [`decode_text_bytes`] — BOM-sniffs UTF-16,
/// lossy-decodes everything else. A valid-UTF-8 file decodes identically either way, so `Auto`
/// only changes outcomes for files that previously errored.
pub(crate) fn read_text_lossy(path: &Path, encoding: TextEncoding) -> std::io::Result<String> {
    match encoding {
        TextEncoding::Utf8Strict => std::fs::read_to_string(path),
        TextEncoding::Auto => Ok(decode_text_bytes(&std::fs::read(path)?)),
    }
}

/// Pure byte-level decode (unit-testable without real files). BOM-sniffs UTF-8/UTF-16LE/UTF-16BE
/// via `encoding_rs::Encoding::for_bom` (which also reports the BOM's byte length so it's
/// stripped, not embedded as a leading U+FEFF/replacement char); falls back to lossy UTF-8
/// decoding for anything without a recognized BOM.
pub(crate) fn decode_text_bytes(bytes: &[u8]) -> String {
    if let Some((enc, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
        if enc == encoding_rs::UTF_16LE || enc == encoding_rs::UTF_16BE {
            let (text, _, _) = enc.decode(bytes);
            return text.into_owned();
        }
        // UTF-8 BOM: strip it, decode the rest as UTF-8 (lossy).
        return String::from_utf8_lossy(&bytes[bom_len..]).into_owned();
    }
    String::from_utf8_lossy(bytes).into_owned()
}

pub struct TextParser;

impl TextParser {
    fn fixed_chunks(&self, source: &Path, text: &str, size: usize, overlap: usize) -> Vec<Chunk> {
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }

        let mut chunks = Vec::new();
        let mut start = 0;
        let mut seq = 0;

        while start < words.len() {
            let end = (start + size).min(words.len());
            let chunk_text = words[start..end].join(" ");
            // Cap each window at MAX_CHUNK_CHARS so a file with few whitespace-separated
            // "words" (minified CSS/HTML, long lines) can't emit a chunk that overflows
            // the embedder's context window. Splits oversized windows into pieces.
            for piece in split_char_budget(&chunk_text, MAX_CHUNK_CHARS) {
                if !piece.trim().is_empty() {
                    chunks.push(Chunk {
                        source: source.to_path_buf(),
                        seq,
                        heading: String::new(),
                        text: piece.to_owned(),
                        language: None,
                    });
                    seq += 1;
                }
            }
            if end == words.len() {
                break;
            }
            // step forward with overlap; .max(1) so a config with overlap >= size can't
            // produce a zero stride and spin the loop forever (matches org.rs's guard).
            start += size.saturating_sub(overlap).max(1);
        }
        chunks
    }
}

impl Parser for TextParser {
    fn accepts_mime(&self, mime: &str) -> bool {
        mime.starts_with("text/plain")
    }

    fn declared_formats(&self) -> &'static [(&'static str, crate::types::Support)] {
        use crate::types::Support::*;
        &[
            ("txt", Full),
            ("log", Full),
            ("conf", Full),
            ("ini", Full),
            ("yaml", Full),
            ("yml", Full),
            ("json", Full),
            ("toml", Full),
            ("xml", Full),
            ("css", Full),
        ]
    }

    fn parse(&self, path: &Path) -> anyhow::Result<Extracted> {
        self.parse_chunked(path, ChunkParams::default())
    }

    fn parse_chunked(&self, path: &Path, chunk: ChunkParams) -> anyhow::Result<Extracted> {
        let text = read_text_lossy(path, chunk.encoding)?;
        let chunks = self.fixed_chunks(path, &text, chunk.size, chunk.overlap);
        Ok(Extracted {
            source: path.to_path_buf(),
            mime: "text/plain".into(),
            chunks,
            edges: Vec::new(),
        })
    }
}

// ──────────────────────────────────────────────────────────────────────────────

pub struct MarkdownParser;

impl Parser for MarkdownParser {
    fn accepts_mime(&self, mime: &str) -> bool {
        mime == "text/markdown" || mime == "text/x-markdown"
    }

    fn declared_formats(&self) -> &'static [(&'static str, crate::types::Support)] {
        use crate::types::Support::*;
        &[("md", Full), ("mdx", Full)]
    }

    fn parse(&self, path: &Path) -> anyhow::Result<Extracted> {
        self.parse_chunked(path, ChunkParams::default())
    }

    fn parse_chunked(&self, path: &Path, chunk: ChunkParams) -> anyhow::Result<Extracted> {
        let raw = read_text_lossy(path, chunk.encoding)?;
        let (frontmatter, body) = split_frontmatter(&raw);

        let mut chunks = chunk_markdown(path, &body, chunk.size, chunk.overlap);

        // Lift frontmatter metadata (title/tags/date/…) into a leading, searchable chunk.
        if let Some(meta) = frontmatter {
            chunks.insert(
                0,
                Chunk {
                    source: path.to_path_buf(),
                    seq: 0,
                    heading: "frontmatter".into(),
                    text: meta,
                    language: None,
                },
            );
            for (i, c) in chunks.iter_mut().enumerate() {
                c.seq = i;
            }
        }

        Ok(Extracted {
            source: path.to_path_buf(),
            mime: "text/markdown".into(),
            chunks,
            edges: Vec::new(),
        })
    }
}

/// Section a Markdown string into heading-breadcrumbed chunks (≤ `chunk_size` words each,
/// `overlap`-word overlap on long sections, each char-capped). Shared by [`MarkdownParser`] and the
/// HTML parser, which converts HTML → Markdown first.
pub(crate) fn chunk_markdown(
    path: &Path,
    markdown: &str,
    chunk_size: usize,
    overlap: usize,
) -> Vec<Chunk> {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES | Options::ENABLE_STRIKETHROUGH;
    let parser = MdParser::new_ext(markdown, opts);

    let mut sections: Vec<(String, String)> = Vec::new(); // (heading_breadcrumb, text)
    let mut current_heading: Vec<String> = Vec::new();
    let mut current_text = String::new();
    let mut in_heading = false;
    let mut heading_buf = String::new();

    for event in parser {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                // flush current section
                if !current_text.trim().is_empty() {
                    sections.push((current_heading.join(" > "), current_text.trim().to_owned()));
                    current_text.clear();
                }
                in_heading = true;
                heading_buf.clear();
                // truncate breadcrumb to current level depth
                let depth = match level {
                    HeadingLevel::H1 => 0,
                    HeadingLevel::H2 => 1,
                    HeadingLevel::H3 => 2,
                    _ => 3,
                };
                current_heading.truncate(depth);
            }
            Event::End(TagEnd::Heading(_)) => {
                in_heading = false;
                if !heading_buf.is_empty() {
                    current_heading.push(heading_buf.trim().to_owned());
                }
            }
            Event::Text(t) | Event::Code(t) => {
                if in_heading {
                    heading_buf.push_str(&t);
                } else {
                    current_text.push_str(&t);
                    current_text.push(' ');
                }
            }
            Event::SoftBreak | Event::HardBreak if !in_heading => {
                current_text.push('\n');
            }
            _ => {}
        }
    }
    // flush last section
    if !current_text.trim().is_empty() {
        sections.push((current_heading.join(" > "), current_text.trim().to_owned()));
    }

    // Split any section that exceeds chunk_size words into smaller chunks.
    let mut chunks = Vec::new();
    let mut seq = 0usize;
    for (heading, text) in sections {
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.len() <= chunk_size {
            // Even a short-word section can be char-huge; cap it.
            for piece in split_char_budget(&text, MAX_CHUNK_CHARS) {
                chunks.push(Chunk {
                    source: path.to_path_buf(),
                    seq,
                    heading: heading.clone(),
                    text: piece.to_owned(),
                    language: None,
                });
                seq += 1;
            }
        } else {
            let mut start = 0;
            while start < words.len() {
                let end = (start + chunk_size).min(words.len());
                let window = words[start..end].join(" ");
                for piece in split_char_budget(&window, MAX_CHUNK_CHARS) {
                    chunks.push(Chunk {
                        source: path.to_path_buf(),
                        seq,
                        heading: heading.clone(),
                        text: piece.to_owned(),
                        language: None,
                    });
                    seq += 1;
                }
                if end == words.len() {
                    break;
                }
                // saturating + .max(1) so a chunk_size <= overlap can't yield a zero stride and
                // spin the loop forever (matches org.rs's guard).
                start += chunk_size.saturating_sub(overlap).max(1);
            }
        }
    }
    chunks
}

#[derive(Default)]
enum FlowToken {
    #[default]
    Start,
    Plain,
    Quoted(u8),
    AfterQuote,
}

#[derive(Default)]
struct FrontmatterFlow {
    depth: usize,
    token: FlowToken,
}

impl FrontmatterFlow {
    // Returns whether the value is still waiting for its first node on a later line.
    fn start_value(&mut self, value: &str) -> bool {
        let mut node = value.trim_start();
        while node.starts_with(['&', '!']) {
            node = node
                .split_once([' ', '\t'])
                .map_or("", |(_, rest)| rest.trim_start());
        }
        if node.starts_with(['{', '[']) {
            self.scan(node);
        }
        node.is_empty() || node.starts_with('#')
    }

    // Track delimiters only in a flow value. Plain and quoted block values can
    // contain literal brackets, and the metadata extractor preserves those.
    fn scan(&mut self, line: &str) {
        let mut bytes = line.bytes().peekable();
        let mut separated = true;
        while let Some(&byte) = bytes.peek() {
            if let FlowToken::Quoted(quote) = self.token {
                if !skip_yaml_quote(&mut bytes, quote) {
                    break;
                }
                self.token = FlowToken::AfterQuote;
                separated = false;
                continue;
            }
            bytes.next();
            match byte {
                b'#' if separated => break,
                b' ' | b'\t' => {
                    separated = true;
                    continue;
                }
                b'{' | b'[' => {
                    self.depth += 1;
                    self.token = FlowToken::Start;
                }
                b'}' | b']' => {
                    self.depth -= 1;
                    if self.depth == 0 {
                        break;
                    }
                    self.token = FlowToken::Plain;
                }
                b',' => self.token = FlowToken::Start,
                b':' if matches!(self.token, FlowToken::AfterQuote)
                    || bytes.peek().is_none_or(u8::is_ascii_whitespace) =>
                {
                    self.token = FlowToken::Start;
                }
                b'?' if matches!(self.token, FlowToken::Start)
                    && bytes.peek().is_none_or(u8::is_ascii_whitespace) => {}
                b'&' | b'!' if matches!(self.token, FlowToken::Start) => {
                    if byte == b'!' && bytes.next_if_eq(&b'<').is_some() {
                        for item in bytes.by_ref() {
                            if item == b'>' {
                                break;
                            }
                        }
                    } else {
                        while bytes
                            .next_if(|b| {
                                !matches!(b, b' ' | b'\t' | b',' | b'[' | b']' | b'{' | b'}')
                            })
                            .is_some()
                        {}
                    }
                }
                b'\'' | b'"' if matches!(self.token, FlowToken::Start) => {
                    self.token = FlowToken::Quoted(byte);
                }
                _ => self.token = FlowToken::Plain,
            }
            separated = false;
        }
    }
}

fn skip_yaml_quote(bytes: &mut std::iter::Peekable<std::str::Bytes<'_>>, quote: u8) -> bool {
    while let Some(byte) = bytes.next() {
        if byte == b'\\' && quote == b'"' {
            bytes.next();
        } else if byte == quote && (quote != b'\'' || bytes.next_if_eq(&quote).is_none()) {
            return true;
        }
    }
    false
}

fn split_frontmatter_field(line: &str) -> Option<(&str, &str)> {
    if !line.starts_with(['\'', '"']) {
        // A plain block key can contain colons. The separator is followed by
        // a space, a tab, or the end of the line.
        let (separator, _) = line.match_indices(':').find(|(index, _)| {
            matches!(line.as_bytes().get(index + 1), None | Some(b' ' | b'\t'))
        })?;
        return Some((&line[..separator], &line[separator + 1..]));
    }
    // A quoted key can contain colons. Keep its original spelling so it
    // remains outside the set of fields the extractor lifts.
    let mut bytes = line.bytes().peekable();
    let quote = bytes.next()?;
    if !skip_yaml_quote(&mut bytes, quote) {
        return None;
    }
    let (key, rest) = line.split_at(line.len() - bytes.len());
    Some((key, rest.trim_start().strip_prefix(':')?))
}

/// Split a leading YAML frontmatter block (`---` … `---`) from the markdown body.
///
/// Returns `(Some("key: val · …"), body)` when a *closed* frontmatter block is present,
/// lifting the top-level `title`/`tags`/`date`/`description`/`author` keys so they become
/// searchable; arbitrary nested YAML is ignored. Returns `(None, raw)` when there is no
/// frontmatter (or it is never closed), leaving a leading `---` horizontal rule intact.
fn split_frontmatter(raw: &str) -> (Option<String>, String) {
    if raw.lines().next().map(str::trim_end) != Some("---") {
        return (None, raw.to_owned());
    }
    let mut fields: Vec<String> = Vec::new();
    let mut root_indent = None;
    let mut flow = FrontmatterFlow::default();
    let mut value_on_next_line = false;
    let mut closed = false;
    let mut consumed = 1; // the opening "---"
    for line in raw.lines().skip(1) {
        consumed += 1;
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        let content = line.trim_start();
        if flow.depth > 0 {
            flow.scan(line);
            continue;
        }
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        // A standalone anchor or tag can precede the root mapping.
        if root_indent.is_none()
            && content.starts_with(['&', '!'])
            && content
                .split_ascii_whitespace()
                .take_while(|word| !word.starts_with('#'))
                .all(|word| word.starts_with(['&', '!']))
        {
            continue;
        }
        let indent = line.len() - content.len();
        let root = *root_indent.get_or_insert(indent);
        if indent != root {
            if value_on_next_line && indent > root {
                value_on_next_line = flow.start_value(content);
            }
            continue;
        }
        value_on_next_line = false;
        if let Some((k, v)) = split_frontmatter_field(content) {
            value_on_next_line = flow.start_value(v);
            let key = k.trim().to_ascii_lowercase();
            if matches!(
                key.as_str(),
                "title" | "tags" | "date" | "description" | "author"
            ) {
                let val = v.trim().trim_matches(|c| c == '"' || c == '\'');
                if !val.is_empty() {
                    fields.push(format!("{key}: {val}"));
                }
            }
        }
    }
    if !closed {
        return (None, raw.to_owned());
    }
    let body = raw.lines().skip(consumed).collect::<Vec<_>>().join("\n");
    let meta = if fields.is_empty() {
        None
    } else {
        Some(fields.join(" · "))
    };
    (meta, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_parser_chunks_plain_text() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        std::fs::write(&p, "one two three four five six seven eight nine ten").unwrap();
        let extracted = TextParser
            .parse_chunked(
                &p,
                ChunkParams {
                    size: 5,
                    overlap: 2,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!extracted.chunks.is_empty());
        assert_eq!(extracted.chunks[0].text, "one two three four five");
    }

    #[test]
    fn decode_text_bytes_transcodes_utf16le_bom() {
        // "hi" in UTF-16LE with a BOM: FF FE 68 00 69 00.
        let bytes: &[u8] = &[0xFF, 0xFE, 0x68, 0x00, 0x69, 0x00];
        assert_eq!(decode_text_bytes(bytes), "hi");
    }

    #[test]
    fn decode_text_bytes_transcodes_utf16be_bom() {
        // "hi" in UTF-16BE with a BOM: FE FF 00 68 00 69.
        let bytes: &[u8] = &[0xFE, 0xFF, 0x00, 0x68, 0x00, 0x69];
        assert_eq!(decode_text_bytes(bytes), "hi");
    }

    #[test]
    fn decode_text_bytes_strips_utf8_bom() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(b"hello");
        assert_eq!(decode_text_bytes(&bytes), "hello");
    }

    #[test]
    fn decode_text_bytes_no_bom_is_lossy_utf8() {
        assert_eq!(decode_text_bytes(b"plain ascii"), "plain ascii");
        // Invalid UTF-8 (a lone continuation byte) is replaced, not rejected — the whole
        // point of "auto" mode is never erroring on a previously-unreadable file.
        let invalid: &[u8] = &[b'a', 0x80, b'b'];
        assert_eq!(decode_text_bytes(invalid), "a\u{FFFD}b");
    }

    #[test]
    fn read_text_lossy_utf8_strict_errors_on_utf16() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        std::fs::write(&p, [0xFF, 0xFE, 0x68, 0x00, 0x69, 0x00]).unwrap();
        assert!(
            read_text_lossy(&p, TextEncoding::Utf8Strict).is_err(),
            "Utf8Strict must preserve the old error-on-invalid-UTF-8 behavior"
        );
        assert_eq!(read_text_lossy(&p, TextEncoding::Auto).unwrap(), "hi");
    }

    #[test]
    fn text_parser_transcodes_a_real_utf16_file_end_to_end() {
        // 1.3: a real UTF-16LE-with-BOM file, named .txt (the common case — a Windows
        // PowerShell redirect or a Notepad "Save as UTF-16" file), must parse into
        // readable chunk text instead of erroring or emitting a garbled chunk.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("notes.txt");
        let mut bytes = vec![0xFF, 0xFE];
        for ch in "hello world".encode_utf16() {
            bytes.extend_from_slice(&ch.to_le_bytes());
        }
        std::fs::write(&p, &bytes).unwrap();
        let extracted = TextParser.parse(&p).unwrap();
        assert_eq!(extracted.chunks.len(), 1);
        assert_eq!(extracted.chunks[0].text, "hello world");
    }

    #[test]
    fn markdown_parser_splits_on_headings() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("test.md");
        std::fs::write(
            &p,
            "# Introduction\n\nSome intro text.\n\n## Background\n\nBackground content here.",
        )
        .unwrap();
        let parser = MarkdownParser;
        let extracted = parser.parse(&p).unwrap();
        assert_eq!(extracted.chunks.len(), 2);
        assert!(extracted.chunks[0].heading.contains("Introduction"));
        assert!(extracted.chunks[1].heading.contains("Background"));
    }

    #[test]
    fn markdown_parser_handles_no_headings() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("flat.md");
        std::fs::write(&p, "Just a paragraph with no headings at all.").unwrap();
        let parser = MarkdownParser;
        let extracted = parser.parse(&p).unwrap();
        assert_eq!(extracted.chunks.len(), 1);
        assert!(extracted.chunks[0].heading.is_empty());
    }

    #[test]
    fn markdown_lifts_frontmatter_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("post.md");
        std::fs::write(
            &p,
            "---\ntitle: My Post\ntags: rust, indexing\ndate: 2026-06-16\n---\n\n# Body\n\nThe actual content.",
        )
        .unwrap();
        let ex = MarkdownParser.parse(&p).unwrap();
        assert_eq!(ex.chunks[0].heading, "frontmatter");
        assert_eq!(ex.chunks[0].seq, 0);
        assert!(
            ex.chunks[0].text.contains("title: My Post"),
            "{}",
            ex.chunks[0].text
        );
        assert!(ex.chunks[0].text.contains("tags: rust, indexing"));
        let body: String = ex
            .chunks
            .iter()
            .skip(1)
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(body.contains("actual content"), "{body}");
        assert!(!body.contains("---"), "fence leaked into body: {body}");
    }

    #[test]
    fn markdown_ignores_nested_frontmatter_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested.md");
        let metadata = [
            "layout:",
            "  title: Nested title",
            "  tags: [nested]",
            "title: My Post",
            "tags: [rust, indexing]",
            "Date: 2026-06-16",
            "description: 'A short description'",
            "author: An Author",
        ];
        for indent in ["", "  "] {
            let metadata = metadata.map(|line| format!("{indent}{line}")).join("\n");
            std::fs::write(
                &path,
                format!("---\n# Metadata\n{metadata}\n---\n\n# Body\n\nThe actual content."),
            )
            .unwrap();

            let extracted = MarkdownParser.parse(&path).unwrap();
            assert_eq!(extracted.chunks.len(), 2);
            assert_eq!(extracted.chunks[0].heading, "frontmatter");
            assert_eq!(
                extracted.chunks[0].text,
                "title: My Post · tags: [rust, indexing] · date: 2026-06-16 · description: A short description · author: An Author"
            );
            assert_eq!(extracted.chunks[1].heading, "Body");
            assert_eq!(extracted.chunks[1].text, "The actual content.");
            assert_eq!(extracted.chunks[1].seq, 1);
        }
    }

    #[test]
    fn markdown_ignores_nested_frontmatter_flow_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("flow.md");
        std::fs::write(
            &path,
            r#"---
title: "Overview"
layout: {
author: Nested editor,
}
date: 2026-06-16
---

# Body

The actual content."#,
        )
        .unwrap();

        let extracted = MarkdownParser.parse(&path).unwrap();
        let [metadata, body] = extracted.chunks.as_slice() else {
            panic!("expected a metadata chunk and a body chunk");
        };
        assert_eq!(metadata.heading, "frontmatter");
        assert_eq!(metadata.text, "title: Overview · date: 2026-06-16");
        assert_eq!(metadata.seq, 0);
        assert_eq!(body.heading, "Body");
        assert_eq!(body.text, "The actual content.");
        assert_eq!(body.seq, 1);
    }

    #[test]
    fn frontmatter_flow_tracks_nested_delimiters_and_quoted_syntax() {
        let raw = r#"---
&metadata !!map
  title: "Overview ["
  layout: &layout !!map { # } ]
  note: "Escaped \" quote
  } on a continuation",
  path: https://example.test/x#fragment,
  editors: [
  { note: 'It''s a literal ] and }',
  author: Nested map editor },
  ],
  description: Nested description,
  }
  tags: [rust, indexing]
  author: O'Brien
  description: Plain [bracket
---
# Body"#;
        let (metadata, body) = split_frontmatter(raw);
        assert_eq!(
            metadata.as_deref(),
            Some(
                "title: Overview [ · tags: [rust, indexing] · author: O'Brien · description: Plain [bracket"
            )
        );
        assert_eq!(body, "# Body");
    }

    #[test]
    fn frontmatter_flow_can_start_on_the_next_line_after_a_quoted_key() {
        let raw = "---\n'settings: layout': # map follows\n  {\nauthor: Nested editor\n  }\ntitle: Overview\n---\nBody";
        assert_eq!(
            split_frontmatter(raw),
            (Some("title: Overview".into()), "Body".into())
        );
    }

    #[test]
    fn frontmatter_preserves_metadata_after_colon_in_plain_key() {
        let raw = "---\ntitle: Overview\nlayout:[preview: disabled\nauthor: Editor\n---\nBody";
        assert_eq!(
            split_frontmatter(raw),
            (
                Some("title: Overview · author: Editor".into()),
                "Body".into()
            )
        );
    }

    #[test]
    fn markdown_lifts_frontmatter_after_root_anchor() {
        assert_markdown_root_property("&metadata");
    }

    #[test]
    fn markdown_lifts_frontmatter_after_root_tag() {
        assert_markdown_root_property("!!map # Metadata mapping");
        assert_markdown_root_property("!<tag:yaml.org,2002:map>");
    }

    fn assert_markdown_root_property(property: &str) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("root-property.md");
        std::fs::write(
            &path,
            format!(
                "---\n{property}\n  title: \"Overview\"\n  layout:\n    author: Nested editor\n  author: 'Editor'\n---\n\n# Body\n\nThe actual content."
            ),
        )
        .unwrap();

        let extracted = MarkdownParser.parse(&path).unwrap();
        let [metadata, body] = extracted.chunks.as_slice() else {
            panic!("expected a metadata chunk and a body chunk for {property}");
        };
        assert_eq!(metadata.heading, "frontmatter");
        assert_eq!(metadata.text, "title: Overview · author: Editor");
        assert_eq!(metadata.seq, 0);
        assert_eq!(body.heading, "Body");
        assert_eq!(body.text, "The actual content.");
        assert_eq!(body.seq, 1);
    }

    #[test]
    fn markdown_without_frontmatter_is_unaffected() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("plain.md");
        std::fs::write(&p, "# Title\n\nNo frontmatter here.").unwrap();
        let ex = MarkdownParser.parse(&p).unwrap();
        assert!(ex.chunks.iter().all(|c| c.heading != "frontmatter"));
        assert!(ex.chunks[0].heading.contains("Title"));
    }

    #[test]
    fn text_parser_terminates_when_overlap_ge_chunk_size() {
        // Degenerate config: overlap (5) >= chunk_size (3). Without the `.max(1)` stride guard
        // the fixed-window loop would advance by 0 and spin forever. Must terminate with a
        // bounded number of chunks over a multi-window input.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("degenerate.txt");
        let text = (0..30)
            .map(|i| format!("w{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        std::fs::write(&p, &text).unwrap();
        let ex = TextParser
            .parse_chunked(
                &p,
                ChunkParams {
                    size: 3,
                    overlap: 5,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!ex.chunks.is_empty());
        assert!(ex.chunks.len() <= 30, "got {} chunks", ex.chunks.len());
    }

    #[test]
    fn markdown_parser_terminates_when_chunk_size_le_overlap() {
        // This pins overlap=100 with chunk_size=2: a chunk_size <= overlap would give a zero
        // stride without the `.max(1)` guard. Must terminate over a >chunk_size body.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("degenerate.md");
        let body = (0..40)
            .map(|i| format!("w{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        std::fs::write(&p, format!("# H\n\n{body}")).unwrap();
        let ex = MarkdownParser
            .parse_chunked(
                &p,
                ChunkParams {
                    size: 2,
                    overlap: 100,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!ex.chunks.is_empty());
        assert!(ex.chunks.len() <= 60, "got {} chunks", ex.chunks.len());
    }
}
