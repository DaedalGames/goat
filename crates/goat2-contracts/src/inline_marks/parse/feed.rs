//! What the feeds of the native apps need besides the marks of a message. They read marks after their Markdown parser, on
//! text without code. They also show messages that are cut out of a longer one or still being written.

use std::borrow::Cow;
use std::ops::Range;

use super::{InlineMarkRank, InlineMarkTone, OPENER, Scanner, without};

/// Stands for a backslash the Markdown parser would take away. As long as it, so offsets stay.
pub const KEPT_ESCAPE: char = '\u{1}';
/// Stands for code, a formula or a link in parsed text: a mark can cover it but never starts or ends inside.
pub const MARK_BLANK: char = '\0';
/// A paragraph repeats its open marks around every image, so deeper nesting is dropped.
const MAX_REPEATED_MARKS: usize = 8;

/// How [Scanner] reads a text of a feed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct FeedMode {
    /// The Markdown parser has read the text: backticks and backslashes are text.
    pub(super) parsed: bool,
    /// The text was cut out of a message, so a closer may have lost its opener.
    pub(super) excerpt: bool,
}

/// A part of a parsed text that stays, by its bytes and its UTF-16 units there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineMarkPiece {
    pub bytes: Range<usize>,
    pub utf16: Range<usize>,
    pub mark: Option<(InlineMarkRank, InlineMarkTone)>,
}

/// What closes the open marks behind a part of a paragraph and opens them again in front of the next.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InlineMarkWrap {
    pub before: String,
    pub after: String,
}

fn feed_scanner(text: &str, streaming: bool, mode: FeedMode) -> Scanner<'_> {
    Scanner {
        feed: Some(mode),
        ..Scanner::new(text, streaming)
    }
}

/// [super::strip_inline_marks] for a feed. An excerpt may start inside a mark, and end in one before its "…".
pub fn strip_feed_marks(text: &str, excerpt: bool) -> Cow<'_, str> {
    let cut = text.strip_suffix('…').filter(|_| excerpt);
    let source = cut.unwrap_or(text);
    let mode = FeedMode {
        parsed: false,
        excerpt,
    };
    let mut scanner = feed_scanner(source, cut.is_some(), mode);
    scanner.blocks(source.len());
    if scanner.cuts.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut stripped = without(source, &scanner.cuts).into_owned();
    if cut.is_some() {
        stripped.push('…');
    }
    Cow::Owned(stripped)
}

/// The source of a message that is still being written, for a parser that reads marks itself: without the start of a mark
/// at its end, and with attributes that are cut off there as far as they are known.
pub fn hold_back_unfinished_mark(text: &str) -> Cow<'_, str> {
    let mut scanner = feed_scanner(text, true, FeedMode::default());
    scanner.blocks(text.len());
    let Some((start, attributes)) = scanner.held else {
        return Cow::Borrowed(text);
    };
    let mut shown = text[..start].to_owned();
    if let Some((rank, tone)) = attributes {
        shown.push_str(&closer(rank, tone));
    }
    Cow::Owned(shown)
}

/// The source with the backslashes kept without which the parsed text would hold another mark, or end one elsewhere.
pub fn keep_mark_escapes(text: &str) -> Cow<'_, str> {
    let mut scanner = feed_scanner(text, false, FeedMode::default());
    scanner.blocks(text.len());
    if scanner.escapes.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut bytes = text.as_bytes().to_vec();
    for at in scanner.escapes {
        bytes[at] = KEPT_ESCAPE as u8;
    }
    String::from_utf8(bytes).map_or(Cow::Borrowed(text), Cow::Owned)
}

/// What the parser found to be code or a formula, with the backslashes of [keep_mark_escapes] back.
pub fn restore_mark_escapes(text: &str) -> Cow<'_, str> {
    if !text.contains(KEPT_ESCAPE) {
        return Cow::Borrowed(text);
    }
    let mut next = text.chars().skip(1);
    let restored = text.chars().map(|c| match (c, next.next()) {
        (KEPT_ESCAPE, Some(':' | '[' | ']' | '{')) => '\\',
        _ => c,
    });
    Cow::Owned(restored.collect())
}

/// The marks of parsed text, where a blank line ends a mark. None when nothing of it is mark syntax.
pub fn parsed_mark_pieces(text: &str) -> Option<Vec<InlineMarkPiece>> {
    let mode = FeedMode {
        parsed: true,
        excerpt: false,
    };
    let mut scanner = feed_scanner(text, false, mode);
    let mut start = 0;
    for (at, _) in text.match_indices('\n') {
        let next = text[at + 1..].trim_start_matches([' ', '\t', '\r']);
        if next.starts_with('\n') {
            scanner.block(Some(start), at, false);
            start = at;
        }
    }
    scanner.block(Some(start), text.len(), false);
    if scanner.cuts.is_empty() {
        return None;
    }

    let mut pieces = Vec::new();
    let mut marks = scanner.marks.iter().peekable();
    // The end of the last cut, in bytes, in UTF-16 units and in bytes without the cuts.
    let (mut at, mut units, mut shown) = (0, 0, 0);
    let utf16 = |range: Range<usize>| text[range].encode_utf16().count();
    for cut in scanner.cuts.iter().chain([&(text.len()..text.len())]) {
        if at < cut.start {
            while marks.next_if(|mark| mark.end <= shown).is_some() {}
            let end = units + utf16(at..cut.start);
            pieces.push(InlineMarkPiece {
                bytes: at..cut.start,
                utf16: units..end,
                mark: marks
                    .peek()
                    .filter(|mark| mark.start <= shown)
                    .map(|mark| (mark.rank, mark.tone)),
            });
            units = end;
            shown += cut.start - at;
        }
        units += utf16(cut.clone());
        at = cut.end;
    }
    Some(pieces)
}

/// The texts between the images of one paragraph are drawn one by one. What goes around each so that a mark which goes on
/// behind an image is whole in all of them. None when marks are nested too deep to repeat.
pub fn wrap_marks_around_parts(parts: &[String], parsed: bool) -> Option<Vec<InlineMarkWrap>> {
    let joined = parts.join("\0");
    let mode = FeedMode {
        parsed,
        excerpt: false,
    };
    let mut scanner = feed_scanner(&joined, false, mode);
    scanner.block(Some(0), joined.len(), false);

    let mut edges: Vec<(usize, Option<(InlineMarkRank, InlineMarkTone)>)> = scanner
        .pairs
        .iter()
        .flat_map(|&(opened, closed, mark)| [(opened, Some(mark)), (closed, None)])
        .collect();
    edges.sort_by_key(|edge| edge.0);
    let mut edges = edges.into_iter().peekable();
    let mut open = Vec::new();
    let mut wraps = Vec::with_capacity(parts.len());
    let mut end = 0;
    for part in parts {
        let before = OPENER.repeat(open.len());
        end += part.len();
        while let Some((_, edge)) = edges.next_if(|edge| edge.0 < end) {
            match edge {
                Some(mark) => open.push(mark),
                None => {
                    open.pop();
                }
            }
        }
        if open.len() > MAX_REPEATED_MARKS {
            return None;
        }
        wraps.push(InlineMarkWrap {
            before,
            after: open
                .iter()
                .rev()
                .map(|&(rank, tone)| closer(rank, tone))
                .collect(),
        });
        end += 1;
    }
    Some(wraps)
}

fn closer(rank: InlineMarkRank, tone: InlineMarkTone) -> String {
    format!("]{{rank={} tone={}}}", rank.number(), tone.as_str())
}

impl Scanner<'_> {
    /// The backslash at "at" outside code. "\[" and "\]" may be the two ends of a formula, and "\](" would be a link without
    /// its backslash. Those the Markdown parser reads.
    pub(super) fn note_escape(&mut self, at: usize, end: usize, open: Option<&mut super::Open>) {
        let label = open.filter(|mark| mark.brackets == 0);
        let is_kept = match self.bytes[at + 1] {
            b':' => self.bytes[at + 1..end].starts_with(OPENER.as_bytes()),
            b'{' => matches!(self.bytes[..at], [.., b']'] | [.., b']', b' ']),
            b'[' => {
                if let Some(mark) = label {
                    mark.escaped_bracket.get_or_insert(at);
                }
                false
            }
            b']' => label.is_some_and(|mark| {
                mark.escaped_bracket.take().is_none()
                    && self.bytes[at + 2..end].first() != Some(&b'(')
            }),
            _ => false,
        };
        if is_kept {
            self.escapes.push(at);
        }
    }
}
