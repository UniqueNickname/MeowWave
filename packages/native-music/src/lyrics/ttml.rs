//! Strict, bounded lyric TTML subset. No DTD, external entities, foreign
//! media, network or styling. Timings are never guessed from malformed input.
use quick_xml::{
    events::{BytesStart, Event},
    name::{Namespace, ResolveResult},
    NsReader,
};

use super::{
    candidate::{Granularity, TextKind, TimedSpan, Timeline},
    LyricsError, LyricsFormat, LyricsLine, LyricsText,
};

mod time;
const TTML: &str = "http://www.w3.org/ns/ttml";
const TTM: &str = "http://www.w3.org/ns/ttml#metadata";
const TTS: &str = "http://www.w3.org/ns/ttml#styling";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
const MAX_BYTES: usize = 512 * 1024;
const MAX_DEPTH: usize = 24;
const MAX_EVENTS: usize = 40_000;
const MAX_LINES: usize = 4096;
const MAX_SPANS: usize = 8192;
const BAD: LyricsError = LyricsError::LyricsFormatUnsupported;

#[derive(Debug, Clone)]
pub struct TtmlLine {
    pub text: String,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
    pub agent: Option<String>,
    pub language: Option<String>,
    pub kind: TextKind,
    pub original_index: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct ParsedTtml {
    pub display: LyricsText,
    pub lines: Vec<TtmlLine>,
    pub timeline: Option<Timeline>,
    pub sections: Vec<(usize, String)>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Tag {
    Root,
    Body,
    Group,
    Paragraph,
    Span,
    Break,
    Ignored,
}

#[derive(Clone)]
struct Frame {
    tag: Tag,
    begin: Option<u64>,
    end: Option<u64>,
    language: Option<String>,
    agent: Option<String>,
    kind: TextKind,
    timed: bool,
    section: bool,
    ruby_text: bool,
}

impl Frame {
    fn root() -> Self {
        Self {
            tag: Tag::Root,
            begin: Some(0),
            end: None,
            language: None,
            agent: None,
            kind: TextKind::Original,
            timed: false,
            section: false,
            ruby_text: false,
        }
    }
    fn line(self, text: &str) -> TtmlLine {
        TtmlLine {
            text: text.split_whitespace().collect::<Vec<_>>().join(" "),
            start_ms: if self.timed { self.begin } else { None },
            end_ms: self.end,
            agent: self.agent,
            language: self.language,
            kind: self.kind,
            original_index: None,
        }
    }
}

struct Word {
    depth: usize,
    offset: usize,
    begin: Option<u64>,
    end: Option<u64>,
    reading: String,
}

struct InlineVariant {
    depth: usize,
    frame: Frame,
    text: String,
}

#[derive(Default)]
struct Parser {
    stack: Vec<Frame>,
    root_seen: bool,
    body_seen: bool,
    paragraph: String,
    word: Option<Word>,
    variant: Option<InlineVariant>,
    spans: Vec<TimedSpan>,
    orphan_text: String,
    word_invalid: bool,
    incomplete_word_coverage: bool,
    lines: Vec<TtmlLine>,
    sections: Vec<(usize, String)>,
    original_index: usize,
    paragraph_variants: usize,
}

fn text_attributes(
    reader: &NsReader<&[u8]>,
    event: &BytesStart<'_>,
    mut frame: Frame,
) -> Result<(Frame, bool, bool), LyricsError> {
    let origin = frame.begin.unwrap_or(0);
    let parent_end = frame.end;
    let mut supplied_begin = false;
    let mut end = None;
    let mut duration = None;
    let mut unsupported = false;
    for attr in event.attributes() {
        let attr = attr.map_err(|_| BAD)?;
        let (ns, name) = reader.resolver().resolve_attribute(attr.key);
        let value = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|_| BAD)?;
        if value.len() > 4096 {
            return Err(BAD);
        }
        match (ns, name.as_ref()) {
            (ResolveResult::Unbound, "begin") => {
                supplied_begin = true;
                frame.begin = time::expressed(&value, origin);
            }
            (ResolveResult::Unbound, "end") => end = Some(time::expressed(&value, origin)),
            (ResolveResult::Unbound, "dur") => duration = Some(time::duration(&value)),
            (ResolveResult::Unbound, "timeContainer") if value != "par" => unsupported = true,
            (ResolveResult::Bound(Namespace(XML)), "lang") => {
                frame.language =
                    (!value.is_empty() && value.len() <= 64).then(|| value.into_owned());
            }
            (ResolveResult::Bound(Namespace(TTM)), "agent") => {
                frame.agent = (!value.is_empty() && value.len() <= 128).then(|| value.into_owned());
            }
            (ResolveResult::Bound(Namespace(TTM)), "role") => {
                frame.kind = match value.as_ref() {
                    "x-section" | "x-instrumental" => {
                        frame.section = true;
                        frame.kind
                    }
                    "translation" => TextKind::Translation,
                    "transliteration" | "romanization" => TextKind::Romanization,
                    _ => frame.kind,
                };
            }
            (ResolveResult::Bound(Namespace(TTS)), "ruby") => frame.ruby_text = value == "text",
            (ResolveResult::Unknown(_), _) => return Err(BAD),
            _ => {}
        }
    }
    let explicit_end = end.is_some() || duration.is_some();
    let mut invalid = unsupported || (supplied_begin && frame.begin.is_none());
    frame.end = match (end, duration, frame.begin) {
        (Some(v), None, _) => {
            invalid |= v.is_none();
            v
        }
        (None, Some(v), Some(begin)) => {
            let end = v
                .and_then(|d| begin.checked_add(d))
                .filter(|end| *end <= time::MAX_MS);
            invalid |= end.is_none();
            end
        }
        (None, None, _) => parent_end,
        _ => {
            invalid = true;
            None
        }
    };
    if frame.begin.is_some_and(|value| value < origin)
        || frame
            .begin
            .zip(frame.end)
            .is_some_and(|(start, end)| start >= end)
        || frame
            .end
            .zip(parent_end)
            .is_some_and(|(end, parent)| end > parent)
    {
        invalid = true;
    }
    if invalid {
        frame.begin = None;
        frame.end = None;
    }
    frame.timed = (frame.timed || supplied_begin) && !invalid;
    Ok((frame, supplied_begin, explicit_end))
}

impl Parser {
    fn start(
        &mut self,
        reader: &NsReader<&[u8]>,
        event: &BytesStart<'_>,
        tt: bool,
    ) -> Result<(), LyricsError> {
        if self.stack.len() >= MAX_DEPTH {
            return Err(BAD);
        }
        let local = event.local_name();
        let parent = self.stack.last().map(|f| f.tag);
        let tag = match (tt, local.as_ref(), parent) {
            (true, "tt", None) if !self.root_seen => {
                self.root_seen = true;
                Tag::Root
            }
            (_, _, None) => return Err(BAD),
            (true, "body", Some(Tag::Root)) if !self.body_seen => {
                self.body_seen = true;
                Tag::Body
            }
            (true, "div", Some(Tag::Body | Tag::Group)) => Tag::Group,
            (true, "p", Some(Tag::Body | Tag::Group)) => Tag::Paragraph,
            (true, "span", Some(Tag::Paragraph | Tag::Span)) => Tag::Span,
            (true, "br", Some(Tag::Paragraph | Tag::Span)) => Tag::Break,
            _ => Tag::Ignored,
        };
        let mut frame = self.stack.last().cloned().unwrap_or_else(Frame::root);
        let inherited_begin = frame.begin;
        frame.tag = tag;
        frame.section = false;
        let (mut frame, explicit, explicit_end) = text_attributes(reader, event, frame)?;
        if inherited_begin.is_none() {
            frame.begin = None;
            frame.end = None;
        }
        if tag == Tag::Paragraph {
            self.paragraph.clear();
            self.paragraph_variants = self.lines.len();
            self.orphan_text.clear();
            self.word = None;
            self.word_invalid = false;
        }
        if tag == Tag::Span
            && self.variant.is_none()
            && self
                .stack
                .iter()
                .rev()
                .find(|p| p.tag == Tag::Paragraph)
                .is_some_and(|p| p.kind != frame.kind)
        {
            self.variant = Some(InlineVariant {
                depth: self.stack.len(),
                frame: frame.clone(),
                text: String::new(),
            });
        }
        if tag == Tag::Span
            && explicit
            && !frame.ruby_text
            && self.word.is_none()
            && self.variant.is_none()
        {
            self.word = Some(Word {
                depth: self.stack.len(),
                offset: self.paragraph.len(),
                begin: frame.begin,
                end: frame.end.filter(|_| explicit_end),
                reading: String::new(),
            });
        }
        if tag == Tag::Break {
            self.text(" ")?;
        }
        self.stack.push(frame);
        Ok(())
    }

    fn text(&mut self, text: &str) -> Result<(), LyricsError> {
        if self
            .stack
            .last()
            .is_some_and(|f| matches!(f.tag, Tag::Paragraph | Tag::Span))
        {
            if self.stack.last().is_some_and(|frame| frame.ruby_text) {
                if let Some(word) = &mut self.word {
                    word.reading.push_str(text);
                }
                return Ok(());
            }
            if let Some(variant) = &mut self.variant {
                if text.len().saturating_add(variant.text.len()) > MAX_BYTES {
                    return Err(BAD);
                }
                variant.text.push_str(text);
                return Ok(());
            }
            if text.len().saturating_add(self.paragraph.len()) > MAX_BYTES {
                return Err(BAD);
            }
            self.paragraph.push_str(text);
            if self.word.is_none() {
                self.orphan_text.push_str(text);
            }
        } else if self.stack.is_empty() && !text.trim().is_empty() {
            return Err(BAD);
        }
        Ok(())
    }

    fn end(&mut self) -> Result<(), LyricsError> {
        let frame = self.stack.pop().ok_or(BAD)?;
        if self
            .variant
            .as_ref()
            .is_some_and(|v| v.depth == self.stack.len())
        {
            let variant = self.variant.take().ok_or(BAD)?;
            if !variant.text.trim().is_empty() {
                if self.lines.len() >= MAX_LINES {
                    return Err(BAD);
                }
                let mut line = variant.frame.line(&variant.text);
                if self
                    .stack
                    .iter()
                    .rev()
                    .find(|frame| frame.tag == Tag::Paragraph)
                    .is_some_and(|frame| frame.kind == TextKind::Original && !frame.section)
                {
                    line.original_index = Some(self.original_index);
                }
                self.lines.push(line);
            }
        }
        if self
            .word
            .as_ref()
            .is_some_and(|w| w.depth == self.stack.len())
        {
            let word = self.word.take().ok_or(BAD)?;
            let text = self.paragraph[word.offset..].trim().to_owned();
            match (word.begin, word.end) {
                (Some(start_ms), Some(end_ms))
                    if !text.is_empty() && self.spans.len() < MAX_SPANS =>
                {
                    if frame.kind == TextKind::Original
                        && !self.stack.iter().any(|frame| frame.section)
                    {
                        self.spans.push(TimedSpan {
                            start_ms,
                            end_ms,
                            text,
                            reading: (!word.reading.trim().is_empty())
                                .then(|| word.reading.trim().to_owned()),
                        });
                    }
                }
                _ => self.word_invalid = true,
            }
        }
        if frame.tag == Tag::Paragraph && self.paragraph.trim().is_empty() {
            self.lines.truncate(self.paragraph_variants);
        }
        if frame.tag == Tag::Paragraph && !self.paragraph.trim().is_empty() {
            if frame.section {
                if self.sections.len() < 128 && self.paragraph.trim().len() <= 256 {
                    self.sections
                        .push((self.original_index, self.paragraph.trim().to_owned()));
                }
                return Ok(());
            }
            if frame.kind == TextKind::Original {
                self.original_index += 1;
            }
            if self.lines.len() >= MAX_LINES {
                return Err(BAD);
            }
            if frame.kind == TextKind::Original
                && (self.word_invalid || !self.orphan_text.trim().is_empty())
            {
                self.incomplete_word_coverage = true;
            }
            self.lines.push(frame.line(&self.paragraph));
        }
        Ok(())
    }
}

pub fn parse_ttml(payload: &str, duration_ms: Option<u64>) -> Result<ParsedTtml, LyricsError> {
    if payload.len() > MAX_BYTES || payload.as_bytes().contains(&0) {
        return Err(BAD);
    }
    let mut reader = NsReader::from_str(payload);
    reader.config_mut().expand_empty_elements = true;
    let mut parser = Parser::default();
    for _ in 0..MAX_EVENTS {
        let event = reader.read_event().map_err(|_| BAD)?;
        match event {
            Event::Start(start) => {
                let (ns, _) = reader.resolver().resolve_element(start.name());
                if matches!(ns, ResolveResult::Unknown(_)) {
                    return Err(BAD);
                }
                parser.start(&reader, &start, ns == ResolveResult::Bound(Namespace(TTML)))?;
            }
            Event::End(_) => parser.end()?,
            Event::Text(value) => parser.text(&value.xml10_content())?,
            Event::CData(value) => parser.text(&value.xml10_content())?,
            Event::GeneralRef(reference) => {
                if let Some(ch) = reference.resolve_char_ref().map_err(|_| BAD)? {
                    let mut encoded = [0_u8; 4];
                    parser.text(ch.encode_utf8(&mut encoded))?;
                } else {
                    let name = reference.xml10_content();
                    let text = quick_xml::escape::resolve_xml_entity(&name).ok_or(BAD)?;
                    parser.text(text)?;
                }
            }
            Event::DocType(_) | Event::PI(_) | Event::Empty(_) => return Err(BAD),
            Event::Eof if parser.stack.is_empty() && parser.root_seen && parser.body_seen => {
                let mut display: Vec<_> = parser
                    .lines
                    .iter()
                    .filter(|line| line.kind == TextKind::Original)
                    .map(|line| LyricsLine {
                        text: line.text.clone(),
                        timestamp_ms: line
                            .start_ms
                            .filter(|t| *t <= duration_ms.unwrap_or(time::MAX_MS)),
                    })
                    .collect();
                if display.is_empty() {
                    return Err(LyricsError::LyricsNotFound);
                }
                let synced = display.iter().all(|line| line.timestamp_ms.is_some())
                    && display
                        .windows(2)
                        .all(|pair| pair[0].timestamp_ms <= pair[1].timestamp_ms);
                if !synced {
                    for line in &mut display {
                        line.timestamp_ms = None;
                    }
                }
                let timeline = Timeline {
                    granularity: Granularity::Word,
                    spans: parser.spans,
                };
                return Ok(ParsedTtml {
                    display: LyricsText {
                        format: if synced {
                            LyricsFormat::Lrc
                        } else {
                            LyricsFormat::Plain
                        },
                        lines: display,
                        offset_ms: 0,
                    },
                    lines: parser.lines,
                    sections: parser.sections,
                    timeline: (synced
                        && !parser.incomplete_word_coverage
                        && timeline.valid(duration_ms))
                    .then_some(timeline),
                });
            }
            Event::Eof => return Err(BAD),
            Event::Decl(_) | Event::Comment(_) => {}
        }
    }
    Err(BAD)
}

#[cfg(test)]
mod tests;
