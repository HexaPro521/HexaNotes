//! Markdown source highlighting for the editor, and wiki links for the preview.

use crate::edit::split_marker;
use eframe::egui::{
    Color32, FontFamily, FontId, Stroke, Visuals,
    text::{LayoutJob, TextFormat},
};
use std::ops::Range;

/// How a stretch of source text is drawn in the editor.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Style {
    pub heading: u8,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    /// List bullets, checkboxes and other block markers.
    pub accent: bool,
    /// Syntax characters and other de-emphasised text.
    pub dim: bool,
}

type Spans = Vec<(Range<usize>, Style)>;

/// Returns the fence characters if the line opens or closes a code block.
fn fence(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start();
    let c = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = t.chars().take_while(|&x| x == c).count();
    (n >= 3 && !(c == '`' && t[n..].contains('`'))).then_some((c, n))
}

/// Calls `f(line_start, line, in_code)` for every line, including its newline.
fn for_lines(text: &str, mut f: impl FnMut(usize, &str, bool)) {
    let mut open: Option<(char, usize)> = None;
    let mut pos = 0;
    for line in text.split_inclusive('\n') {
        let mark = fence(line);
        let in_code = open.is_some() || mark.is_some();
        match (open, mark) {
            (None, Some(m)) => open = Some(m),
            (Some((c, n)), Some((c2, n2)))
                if c == c2 && n2 >= n && line.trim().chars().all(|x| x == c) =>
            {
                open = None;
            }
            _ => {}
        }
        f(pos, line, in_code);
        pos += line.len();
    }
}

/// Splits the text into styled spans that cover it exactly, in order.
pub fn highlight(text: &str) -> Spans {
    let mut out = Spans::new();
    for_lines(text, |start, line, in_code| {
        let end = start + line.len();
        if in_code {
            out.push((start..end, Style { code: true, ..Default::default() }));
            return;
        }
        let (ws, marker, content) = split_marker(line);
        let mut base = Style::default();
        let mut mark = Style { accent: true, ..Default::default() };
        if marker.starts_with('#') {
            base.heading = (marker.len() - 1) as u8;
            base.bold = true;
            mark = Style { dim: true, accent: false, ..base };
        } else if marker.starts_with('>') {
            base.italic = true;
            base.dim = true;
        } else if marker.len() == 6 && !marker.contains("[ ]") && marker.contains('[') {
            base.strike = true;
            base.dim = true;
        } else if matches!(line.trim(), "---" | "***" | "___") {
            base.dim = true;
        }
        let content_at = start + ws.len() + marker.len();
        if content_at > start {
            out.push((start..content_at, mark));
        }
        inline(content, content_at, base, &mut out);
    });
    out
}

fn inline(text: &str, offset: usize, base: Style, out: &mut Spans) {
    let bytes = text.as_bytes();
    let mut plain = 0;
    let mut i = 0;
    let dim = Style { dim: true, ..base };
    while i < bytes.len() {
        let rest = &text[i..];
        // (opening length, content length, closing length, content style)
        let hit = match bytes[i] {
            b'\\' => {
                // Skip the escaped character, whatever its width.
                i += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
                continue;
            }
            b'`' => {
                let n = rest.bytes().take_while(|&b| b == b'`').count();
                rest[n..]
                    .find(&rest[..n])
                    .map(|len| (n, len, n, Style { code: true, ..base }))
                    .or(Some((n, 0, 0, base)))
            }
            b'*' | b'_' => {
                let word_before =
                    text[..i].chars().next_back().is_some_and(char::is_alphanumeric);
                if bytes[i] == b'_' && word_before {
                    None
                } else {
                    let n = rest.bytes().take_while(|&b| b == bytes[i]).count().min(3);
                    let style = Style { bold: base.bold || n >= 2, italic: base.italic || n != 2, ..base };
                    closing(rest, n).map(|len| (n, len, n, style))
                }
            }
            b'~' if rest.starts_with("~~") => {
                closing(rest, 2).map(|len| (2, len, 2, Style { strike: true, ..base }))
            }
            b'[' if rest.starts_with("[[") => {
                wiki_link(rest).map(|(_, _, len)| (2, len - 4, 2, Style { link: true, ..base }))
            }
            b'[' => link(rest).map(|(label, tail)| (1, label, tail, Style { link: true, ..base })),
            b'h' if rest.starts_with("https://") || rest.starts_with("http://") => {
                let len = rest.find(|c: char| c.is_whitespace() || "<>)]\"".contains(c));
                Some((0, len.unwrap_or(rest.len()), 0, Style { link: true, ..base }))
            }
            _ => None,
        };
        let Some((open, len, close, style)) = hit else {
            i += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        let mut push = |r: Range<usize>, s: Style| {
            if !r.is_empty() {
                out.push((offset + r.start..offset + r.end, s));
            }
        };
        let (a, b, c) = (i + open, i + open + len, i + open + len + close);
        push(plain..i, base);
        push(i..a, dim);
        push(a..b, style);
        push(b..c, dim);
        i = c;
        plain = c;
    }
    if plain < text.len() {
        out.push((offset + plain..offset + text.len(), base));
    }
}

/// Length of the text between an opening run of `n` markers and its closing run.
fn closing(rest: &str, n: usize) -> Option<usize> {
    let (open, body) = rest.split_at(n);
    if body.starts_with(char::is_whitespace) {
        return None;
    }
    let mut from = 0;
    while let Some(at) = body[from..].find(open).map(|p| from + p) {
        let run = body[at..].bytes().take_while(|&b| b == open.as_bytes()[0]).count();
        if at > 0 && run == n && !body[..at].ends_with(char::is_whitespace) {
            return Some(at);
        }
        from = at + run;
    }
    None
}

/// Parses `[label](url)`, returning the label length and the length of `](url)`.
fn link(rest: &str) -> Option<(usize, usize)> {
    let label = rest[1..].find(']')?;
    let tail = &rest[1 + label..];
    if !tail.starts_with("](") {
        return None;
    }
    Some((label, tail.find(')')? + 1))
}

/// Parses `[[Title]]` or `[[Title|label]]` into title, label and total length.
fn wiki_link(rest: &str) -> Option<(&str, &str, usize)> {
    let inner = &rest[2..rest.find("]]")?];
    if inner.trim().is_empty() || inner.contains(['[', ']', '\n']) {
        return None;
    }
    let (title, label) = inner.split_once('|').unwrap_or((inner, inner));
    if title.trim().is_empty() {
        return None;
    }
    let label = if label.trim().is_empty() { title } else { label };
    Some((title.trim(), label.trim(), inner.len() + 4))
}

/// Markdown in which `[[wiki links]]` have become ordinary links.
pub struct Linked {
    pub text: String,
    /// Link destination and the note title it stands for.
    pub links: Vec<(String, String)>,
    /// For each replaced link: its end in `text`, and its end in the source.
    ends: Vec<(usize, usize)>,
}

impl Linked {
    /// Maps a position outside any link back to the original source.
    pub fn source_pos(&self, pos: usize) -> usize {
        match self.ends.iter().rev().find(|(end, _)| *end <= pos) {
            Some((end, source)) => source + (pos - end),
            None => pos,
        }
    }
}

pub fn resolve_wiki_links(source: &str) -> Linked {
    let mut out = Linked { text: String::new(), links: Vec::new(), ends: Vec::new() };
    for_lines(source, |start, line, in_code| {
        if in_code || !line.contains("[[") {
            out.text += line;
            return;
        }
        let mut i = 0;
        while i < line.len() {
            let rest = &line[i..];
            let mut take = rest.chars().next().map_or(1, char::len_utf8);
            if rest.starts_with('\\') {
                take += rest[1..].chars().next().map_or(0, char::len_utf8);
            } else if rest.starts_with('`') {
                let n = rest.bytes().take_while(|&b| b == b'`').count();
                take = rest[n..].find(&rest[..n]).map_or(n, |len| len + 2 * n);
            } else if rest.starts_with("[[")
                && let Some((title, label, len)) = wiki_link(rest)
            {
                let mut dest = String::from("hexanote:");
                for b in title.bytes() {
                    dest += &format!("{b:02x}");
                }
                out.text.push('[');
                for c in label.chars() {
                    if c.is_ascii_punctuation() {
                        out.text.push('\\');
                    }
                    out.text.push(c);
                }
                out.text += &format!("]({dest})");
                out.links.push((dest, title.to_owned()));
                out.ends.push((out.text.len(), start + i + len));
                i += len;
                continue;
            }
            out.text += &rest[..take];
            i += take;
        }
    });
    out
}

/// Lays out highlighted source, marking search matches.
pub fn layout_job(
    text: &str,
    size: f32,
    visuals: &Visuals,
    matches: &[Range<usize>],
    current: Option<usize>,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut next = 0;
    for (range, style) in highlight(text) {
        let mut pos = range.start;
        while pos < range.end {
            while next < matches.len() && matches[next].end <= pos {
                next += 1;
            }
            let mut format = text_format(style, size, visuals);
            let mut end = range.end;
            if let Some(m) = matches.get(next) {
                if m.start <= pos {
                    end = end.min(m.end);
                    let active = current == Some(next);
                    format.background = Color32::from_rgb(0xE8, 0xA0, 0x2C)
                        .gamma_multiply(if active { 0.85 } else { 0.35 });
                    if active {
                        format.color = Color32::BLACK;
                    }
                } else {
                    end = end.min(m.start);
                }
            }
            job.append(&text[pos..end], 0.0, format);
            pos = end;
        }
    }
    if job.sections.is_empty() {
        job.append("", 0.0, text_format(Style::default(), size, visuals));
    }
    job
}

fn text_format(s: Style, size: f32, v: &Visuals) -> TextFormat {
    let scale = match s.heading {
        1 => 1.6,
        2 => 1.35,
        3 => 1.18,
        _ => 1.0,
    };
    let family = if s.code {
        FontFamily::Monospace
    } else if s.bold {
        FontFamily::Name("bold".into())
    } else {
        FontFamily::Proportional
    };
    let size = size * scale * if s.code { 0.93 } else { 1.0 };
    let color = if s.accent || s.link {
        v.hyperlink_color
    } else if s.dim {
        v.weak_text_color()
    } else if s.heading > 0 || s.bold {
        v.strong_text_color()
    } else {
        v.text_color()
    };
    TextFormat {
        font_id: FontId::new(size, family),
        color,
        italics: s.italic,
        strikethrough: if s.strike { Stroke::new(1.0, color) } else { Stroke::NONE },
        background: if s.code { v.code.bg_color } else { Color32::TRANSPARENT },
        line_height: Some((size * 1.5).round()),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRICKY: &[&str] = &[
        "",
        "\n\n",
        "# Title\ntext **bold** and *it* `code` ~~no~~ [a](b) [[Note]]\n",
        "- [x] done é\n1. one\n> quote **b**\n---",
        "```rust\n**not bold** [[x]]\n```\nafter **b**",
        "```\nunclosed é",
        "\\",
        "\\é **é** *",
        "****", "**", "* *", "[[", "[[]]", "[", "[a](", "`", "``a`", "~~", "~~~~",
        "日本語 **太字** https://a.b/日本 [[日|本]]",
        "snake_case_name _it_",
    ];

    #[test]
    fn spans_cover_the_text_exactly() {
        for text in TRICKY {
            let mut pos = 0;
            for (r, _) in highlight(text) {
                assert_eq!(r.start, pos, "{text:?}");
                assert!(text.is_char_boundary(r.end), "{text:?}");
                pos = r.end;
            }
            assert_eq!(pos, text.len(), "{text:?}");
            let found = crate::edit::find_all(text, "o");
            let job = layout_job(text, 15.0, &Visuals::dark(), &found, Some(0));
            assert_eq!(job.text, *text);
            resolve_wiki_links(text);
        }
    }

    fn styled(text: &str, pick: fn(&Style) -> bool) -> Vec<&str> {
        highlight(text).into_iter().filter(|(_, s)| pick(s)).map(|(r, _)| &text[r]).collect()
    }

    #[test]
    fn inline_styles() {
        assert_eq!(styled("a **b c** d", |s| s.bold), ["b c"]);
        assert_eq!(styled("*i* and 2 * 3 * 4", |s| s.italic), ["i"]);
        assert!(styled("snake_case_name", |s| s.italic).is_empty());
        assert_eq!(styled("x `**y**` z", |s| s.code), ["**y**"]);
        assert_eq!(styled("```\n**y**\n```\nz", |s| s.code), ["```\n", "**y**\n", "```\n"]);
    }

    #[test]
    fn wiki_links_map_back_to_source() {
        let src = "see [[My Note]] and [[B|label]]\n- [ ] task `[[no]]`";
        let l = resolve_wiki_links(src);
        let titles: Vec<_> = l.links.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(titles, ["My Note", "B"]);
        assert!(l.text.contains("[label]("));
        assert!(l.text.contains("`[[no]]`"));
        let pos = l.text.find("[ ]").unwrap();
        assert_eq!(l.source_pos(pos), src.find("[ ]").unwrap());
        assert_eq!(l.source_pos(1), 1);
    }
}
