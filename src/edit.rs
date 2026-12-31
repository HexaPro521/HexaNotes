//! Text editing operations behind the toolbar and shortcuts.
//!
//! Everything here works on byte ranges and returns the new selection.

use std::ops::Range;

type Sel = Range<usize>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Line {
    Heading(usize),
    Bullet,
    Numbered,
    Task,
    Quote,
}

pub fn char_to_byte(text: &str, chars: usize) -> usize {
    text.char_indices().nth(chars).map_or(text.len(), |(i, _)| i)
}

pub fn byte_to_char(text: &str, byte: usize) -> usize {
    text[..byte].chars().count()
}

/// Browsers count text in UTF-16 units.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn utf16_to_byte(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (i, c) in text.char_indices() {
        if seen >= units {
            return i;
        }
        seen += c.len_utf16();
    }
    text.len()
}

#[cfg(any(test, target_arch = "wasm32"))]
pub fn byte_to_utf16(text: &str, byte: usize) -> usize {
    text[..byte].encode_utf16().count()
}

/// Expands a range to whole lines, without the final newline.
fn line_span(text: &str, sel: &Sel) -> Range<usize> {
    let start = text[..sel.start].rfind('\n').map_or(0, |i| i + 1);
    let end = text[sel.end..].find('\n').map_or(text.len(), |i| sel.end + i);
    start..end
}

/// Wraps the selection in `marker`, or unwraps it if it is already wrapped.
pub fn toggle_wrap(text: &mut String, sel: Sel, marker: &str) -> Sel {
    let len = marker.len();
    let first = marker.chars().next().unwrap_or('*');
    // Count runs so that italic (`*`) isn't confused by bold (`**`).
    let has = |run: usize| if marker == "*" { run % 2 == 1 } else { run >= len };
    let before = text[..sel.start].chars().rev().take_while(|&c| c == first).count();
    let after = text[sel.end..].chars().take_while(|&c| c == first).count();
    if has(before) && has(after) {
        text.replace_range(sel.end..sel.end + len, "");
        text.replace_range(sel.start - len..sel.start, "");
        return sel.start - len..sel.end - len;
    }
    let inner = &text[sel.clone()];
    let lead = inner.chars().take_while(|&c| c == first).count();
    let trail = inner.chars().rev().take_while(|&c| c == first).count();
    if inner.len() >= lead + trail && inner.len() > 2 * len && has(lead) && has(trail) {
        text.replace_range(sel.end - len..sel.end, "");
        text.replace_range(sel.start..sel.start + len, "");
        return sel.start..sel.end - 2 * len;
    }
    text.insert_str(sel.end, marker);
    text.insert_str(sel.start, marker);
    sel.start + len..sel.end + len
}

/// Splits a line into indentation, block marker (if any) and content.
pub fn split_marker(line: &str) -> (&str, &str, &str) {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    let (ws, rest) = line.split_at(indent);
    let hashes = rest.bytes().take_while(|&b| b == b'#').count();
    let mut len = 0;
    if (1..=6).contains(&hashes) && rest[hashes..].starts_with(' ') {
        len = hashes + 1;
    } else if rest.starts_with("> ") {
        len = 2;
    } else if ["- ", "* ", "+ "].iter().any(|m| rest.starts_with(m)) {
        len = 2;
        if ["[ ] ", "[x] ", "[X] "].iter().any(|m| rest[2..].starts_with(m)) {
            len = 6;
        }
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if (1..=9).contains(&digits)
            && (rest[digits..].starts_with(". ") || rest[digits..].starts_with(") "))
        {
            len = digits + 2;
        }
    }
    let (marker, content) = rest.split_at(len);
    (ws, marker, content)
}

fn marker_kind(marker: &str) -> Option<Line> {
    match marker.as_bytes() {
        [] => None,
        [b'#', ..] => Some(Line::Heading(marker.len() - 1)),
        [b'>', ..] => Some(Line::Quote),
        [b'0'..=b'9', ..] => Some(Line::Numbered),
        _ if marker.len() == 6 => Some(Line::Task),
        _ => Some(Line::Bullet),
    }
}

/// Applies `edit` to each selected line. A lone cursor keeps its place in the line.
fn map_lines(text: &mut String, sel: Sel, mut edit: impl FnMut(usize, &str) -> String) -> Sel {
    let span = line_span(text, &sel);
    let old = text[span.clone()].to_owned();
    let new = old.split('\n').enumerate().map(|(i, l)| edit(i, l)).collect::<Vec<_>>().join("\n");
    text.replace_range(span.clone(), &new);
    if sel.is_empty() {
        let from_end = span.end - sel.end;
        let pos = span.start + new.len().saturating_sub(from_end);
        pos..pos
    } else {
        span.start..span.start + new.len()
    }
}

/// Turns the selected lines into headings, lists and so on, or back into plain text.
pub fn toggle_line(text: &mut String, sel: Sel, kind: Line) -> Sel {
    let span = line_span(text, &sel);
    let multi = text[span.clone()].contains('\n');
    let skip = |line: &str| multi && line.trim().is_empty();
    let remove = text[span]
        .split('\n')
        .filter(|l| !skip(l))
        .all(|l| marker_kind(split_marker(l).1) == Some(kind));
    let mut number = 0;
    map_lines(text, sel, |_, line| {
        if skip(line) {
            return line.to_owned();
        }
        let (ws, _, content) = split_marker(line);
        if remove {
            return format!("{ws}{content}");
        }
        number += 1;
        match kind {
            Line::Heading(n) => format!("{} {content}", "#".repeat(n)),
            Line::Bullet => format!("{ws}- {content}"),
            Line::Numbered => format!("{ws}{number}. {content}"),
            Line::Task => format!("{ws}- [ ] {content}"),
            Line::Quote => format!("{ws}> {content}"),
        }
    })
}

/// Handles Tab / Shift+Tab. Returns `None` when Tab should be typed normally.
pub fn indent(text: &mut String, sel: Sel, outdent: bool) -> Option<Sel> {
    if outdent {
        return Some(map_lines(text, sel, |_, line| {
            if let Some(rest) = line.strip_prefix('\t') {
                return rest.to_owned();
            }
            let n = line.bytes().take(4).take_while(|&b| b == b' ').count();
            line[n..].to_owned()
        }));
    }
    let span = line_span(text, &sel);
    let in_list = matches!(
        marker_kind(split_marker(&text[span]).1),
        Some(Line::Bullet | Line::Numbered | Line::Task)
    );
    if sel.is_empty() && !in_list {
        return None;
    }
    Some(map_lines(text, sel, |_, line| {
        if line.is_empty() { String::new() } else { format!("    {line}") }
    }))
}

/// Handles Enter inside a list or quote: starts the next item, or ends the list
/// when the current item is empty. Returns `None` for an ordinary newline.
pub fn continue_list(text: &mut String, cursor: usize) -> Option<Sel> {
    let span = line_span(text, &(cursor..cursor));
    let (ws, marker, content) = split_marker(&text[span.clone()]);
    let kind = marker_kind(marker)?;
    if matches!(kind, Line::Heading(_)) || cursor < span.start + ws.len() + marker.len() {
        return None;
    }
    if content.trim().is_empty() {
        text.replace_range(span.clone(), "");
        return Some(span.start..span.start);
    }
    let next = match kind {
        Line::Numbered => {
            let digits = marker.len() - 2;
            let n: u64 = marker[..digits].parse().ok()?;
            format!("{}{}", n + 1, &marker[digits..])
        }
        Line::Task => format!("{}[ ] ", &marker[..2]),
        _ => marker.to_owned(),
    };
    let insert = format!("\n{ws}{next}");
    text.insert_str(cursor, &insert);
    let pos = cursor + insert.len();
    Some(pos..pos)
}

/// Replaces the selection with a link and selects the part left to fill in.
pub fn insert_link(text: &mut String, sel: Sel) -> Sel {
    let label = text[sel.clone()].to_owned();
    if label.starts_with("http://") || label.starts_with("https://") {
        text.replace_range(sel.clone(), &format!("[text]({label})"));
        return sel.start + 1..sel.start + 5;
    }
    let label = if label.is_empty() { "text".to_owned() } else { label };
    text.replace_range(sel.clone(), &format!("[{label}](https://)"));
    let url = sel.start + label.len() + 3;
    url..url + "https://".len()
}

pub fn code_block(text: &mut String, sel: Sel) -> Sel {
    let span = line_span(text, &sel);
    let inner = text[span.clone()].to_owned();
    text.replace_range(span.clone(), &format!("```\n{inner}\n```"));
    let start = span.start + 4;
    start..start + inner.len()
}

pub fn insert(text: &mut String, sel: Sel, what: &str) -> Sel {
    text.replace_range(sel.clone(), what);
    let pos = sel.start + what.len();
    pos..pos
}

/// Inserts a block on lines of its own.
pub fn insert_block(text: &mut String, sel: Sel, block: &str) -> Sel {
    let before = &text[..sel.start];
    let lead = if before.is_empty() || before.ends_with("\n\n") {
        ""
    } else if before.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    insert(text, sel, &format!("{lead}{block}\n"))
}

/// Case-insensitive search, returning non-overlapping byte ranges.
/// Replaces a text everywhere, except in where links and pictures lead to. Returns how often.
pub fn replace_all(text: &str, find: &str, with: &str, exact: bool) -> (String, usize) {
    let mut found = find_all(text, find);
    if exact {
        found.retain(|r| &text[r.clone()] == find);
    }
    if found.is_empty() {
        return (text.to_owned(), 0);
    }
    // The parts in `](here)`, and addresses that stand alone.
    let mut keep: Vec<Range<usize>> = text.match_indices("](").map(|(i, _)| i + 2..text[i + 2..].find([')', '\n']).map_or(text.len(), |n| i + 2 + n)).collect();
    for start in ["https://", "http://"] {
        keep.extend(text.match_indices(start).map(|(i, _)| i..text[i..].find(|c: char| c.is_whitespace() || ")>\"".contains(c)).map_or(text.len(), |n| i + n)));
    }
    found.retain(|r| !keep.iter().any(|k| r.start < k.end && k.start < r.end));
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for r in &found {
        out += &text[at..r.start];
        out += with;
        at = r.end;
    }
    out += &text[at..];
    (out, found.len())
}

/// Places of a text, in capitals or not.
pub fn find_all(text: &str, needle: &str) -> Vec<Range<usize>> {
    let needle: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let match_at = |start: usize| -> Option<usize> {
        let mut want = needle.iter();
        for (i, c) in text[start..].char_indices() {
            for l in c.to_lowercase() {
                if want.next() != Some(&l) {
                    return None;
                }
            }
            if want.len() == 0 {
                return Some(start + i + c.len_utf8());
            }
        }
        None
    };
    let mut out = Vec::new();
    let mut resume = 0;
    for (i, _) in text.char_indices() {
        if i >= resume && let Some(end) = match_at(i) {
            out.push(i..end);
            resume = end;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `f` on text where `|` marks the selection ends (or a lone cursor).
    fn run(input: &str, f: impl Fn(&mut String, Sel) -> Sel) -> String {
        let a = input.find('|').unwrap();
        let mut text = input.replacen('|', "", 1);
        let b = text.find('|').unwrap_or(a);
        text = text.replacen('|', "", 1);
        let sel = f(&mut text, a..b);
        text.insert(sel.end, '|');
        if !sel.is_empty() {
            text.insert(sel.start, '|');
        }
        text
    }

    #[test]
    fn utf16_offsets() {
        let text = "aé😀b";
        for (byte, units) in [(0, 0), (1, 1), (3, 2), (7, 4), (8, 5)] {
            assert_eq!(utf16_to_byte(text, units), byte);
            assert_eq!(byte_to_utf16(text, byte), units);
        }
        assert_eq!(utf16_to_byte(text, 99), 8);
    }

    #[test]
    fn wrap_toggles_both_ways() {
        let bold = |t: &mut String, s| toggle_wrap(t, s, "**");
        let italic = |t: &mut String, s| toggle_wrap(t, s, "*");
        assert_eq!(run("a |é| c", bold), "a **|é|** c");
        assert_eq!(run("a **|é|** c", bold), "a |é| c");
        assert_eq!(run("a |**é**| c", bold), "a |é| c");
        assert_eq!(run("**|b|**", italic), "***|b|***");
        assert_eq!(run("***|b|***", italic), "**|b|**");
        assert_eq!(run("x |", bold), "x **|**");
        assert_eq!(run("x **|**", bold), "x |");
        assert_eq!(run("|**|", bold), "**|**|**");
    }

    #[test]
    fn line_markers() {
        let task = |t: &mut String, s| toggle_line(t, s, Line::Task);
        let num = |t: &mut String, s| toggle_line(t, s, Line::Numbered);
        assert_eq!(run("ab|c", task), "- [ ] ab|c");
        assert_eq!(run("- [x] ab|c", task), "ab|c");
        assert_eq!(run("- |a\n\n- b|", num), "|1. a\n\n2. b|");
        assert_eq!(run("# a|", |t, s| toggle_line(t, s, Line::Heading(2))), "## a|");
        assert_eq!(run("|", |t, s| toggle_line(t, s, Line::Bullet)), "- |");
    }

    #[test]
    fn enter_continues_lists() {
        let enter = |t: &mut String, s: Sel| continue_list(t, s.start).unwrap_or(s);
        assert_eq!(run("- a|", enter), "- a\n- |");
        assert_eq!(run("  9. a|b", enter), "  9. a\n  10. |b");
        assert_eq!(run("- [x] a|", enter), "- [x] a\n- [ ] |");
        assert_eq!(run("- a\n- |", enter), "- a\n|");
        assert_eq!(run("|- a", enter), "|- a");
        assert_eq!(run("plain|", enter), "plain|");
        assert_eq!(run("# h|", enter), "# h|");
    }

    #[test]
    fn indentation() {
        let tab = |t: &mut String, s: Sel| indent(t, s.clone(), false).unwrap_or(s);
        let back = |t: &mut String, s: Sel| indent(t, s.clone(), true).unwrap_or(s);
        assert_eq!(run("- a|", tab), "    - a|");
        assert_eq!(run("plain|", tab), "plain|");
        assert_eq!(run("|a\nb|", tab), "|    a\n    b|");
        assert_eq!(run("    - a|", back), "- a|");
        assert_eq!(run("|\ta\n  b|", back), "|a\nb|");
        // Cursor inside the removed whitespace must stay on its own line.
        assert_eq!(run("x\n  |  a", back), "x\n|a");
    }

    #[test]
    fn links_and_blocks() {
        assert_eq!(run("|site|", insert_link), "[site](|https://|)");
        assert_eq!(run("|https://a.b|", insert_link), "[|text|](https://a.b)");
        assert_eq!(run("|x|", code_block), "```\n|x|\n```");
        assert_eq!(run("a|", |t, s| insert_block(t, s, "---")), "a\n\n---\n|");
    }

    #[test]
    fn find_ignores_case_and_keeps_offsets() {
        assert_eq!(find_all("É é e", "é"), [0..2, 3..5]);
        assert_eq!(find_all("aaaa", "AA"), [0..2, 2..4]);
        // 'İ' lowercases to two chars; offsets must stay on char boundaries.
        assert_eq!(find_all("İx X", "x"), [2..3, 4..5]);
        assert!(find_all("abc", "").is_empty());
    }
}
