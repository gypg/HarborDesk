//! Bounded Folia-compatible word timing. Wire format version is explicit;
//! corrupt compressed/encrypted data never yields a partially accepted song.
use base64::{engine::general_purpose::STANDARD, Engine};
use flate2::{Decompress, FlushDecompress, Status};
use serde::{Deserialize, Serialize};
use std::{fmt, io::Read, path::Path};

pub const MAX_BYTES: usize = 1024 * 1024;
pub const MAX_DOCUMENT_BYTES: usize = 8 * MAX_BYTES;
const MAX_TIME: u64 = 86_400_000;
const MAX_LINES: usize = 2000;
const MAX_WORDS: usize = 16_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Lrc,
    Yrc,
    Qrc,
    Krc,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorCode {
    Size,
    Encoding,
    Version,
    Syntax,
    Timeline,
    Compression,
    Encryption,
    Xml,
    Io,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Error {
    pub code: ErrorCode,
    pub line: usize,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "lyrics-{:?}:line={}", self.code, self.line)
    }
}
impl std::error::Error for Error {}
fn err(code: ErrorCode, line: usize) -> Error {
    Error { code, line }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Word {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub words: Vec<Word>,
    pub translation: Option<String>,
    pub romanization: Option<String>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub version: u32,
    pub format: Format,
    pub lines: Vec<Line>,
}

impl Document {
    pub fn parse(format: Format, data: &[u8]) -> Result<Self, Error> {
        if data.len() > MAX_BYTES {
            return Err(err(ErrorCode::Size, 0));
        }
        if format == Format::Qrc {
            match std::str::from_utf8(data) {
                Ok(s)
                    if !s.trim_start().starts_with(['[', '<'])
                        && !s.trim().is_empty()
                        && s.trim().bytes().all(|b| b.is_ascii_hexdigit()) =>
                {
                    return Self::qrc_hex(s)
                }
                Err(_) => return Self::qrc_encrypted(data),
                Ok(s)
                    if !s
                        .trim_start_matches('\u{feff}')
                        .trim_start()
                        .starts_with(['[', '<'])
                        && !s.trim().is_empty() =>
                {
                    return Self::qrc_encrypted(data)
                }
                _ => {}
            }
        }
        if format == Format::Lrc {
            let lyrics = crate::Lyrics::parse(data).map_err(|_| err(ErrorCode::Encoding, 0))?;
            let cues = lyrics.cues();
            if cues.len() > MAX_LINES {
                return Err(err(ErrorCode::Size, 0));
            }
            let mut lines = Vec::new();
            for cue in cues {
                let start = cue.start_ms().max(0) as u64;
                let end = cues
                    .get(cues.partition_point(|c| c.start_ms() <= cue.start_ms()))
                    .map_or(MAX_TIME, |c| c.start_ms().max(0) as u64);
                lines.push(Line {
                    start_ms: start,
                    end_ms: end,
                    text: cue.text().into(),
                    words: vec![],
                    translation: None,
                    romanization: None,
                });
            }
            let doc = Self {
                version: 1,
                format,
                lines,
            };
            doc.validate()?;
            return Ok(doc);
        }
        let decoded;
        let mut data = data;
        if format == Format::Krc && data.starts_with(b"krc") {
            if !data.starts_with(b"krc1") {
                return Err(err(ErrorCode::Version, 0));
            }
            const KEY: [u8; 16] = [
                64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105,
            ];
            let zipped: Vec<_> = data[4..]
                .iter()
                .enumerate()
                .map(|(i, b)| b ^ KEY[i % 16])
                .collect();
            decoded = inflate(&zipped, false)?;
            data = &decoded;
        }
        let text = std::str::from_utf8(data)
            .map_err(|_| err(ErrorCode::Encoding, 0))?
            .trim_start_matches('\u{feff}');
        if text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            return Err(err(ErrorCode::Encoding, 0));
        }
        let xml;
        let text = if format == Format::Qrc && text.trim_start().starts_with('<') {
            xml = xml_content(text)?;
            xml.as_str()
        } else {
            text
        };
        let mut lines = Vec::new();
        let mut language = None;
        for (index, source) in text.lines().enumerate() {
            let no = index + 1;
            if no > MAX_LINES * 2 || source.len() > 16384 {
                return Err(err(ErrorCode::Size, no));
            }
            let source = source.trim_start();
            if source.is_empty() {
                continue;
            }
            if format == Format::Yrc && source.starts_with('{') {
                let metadata: serde_json::Value =
                    serde_json::from_str(source).map_err(|_| err(ErrorCode::Syntax, no))?;
                if metadata["t"].as_u64().filter(|t| *t <= MAX_TIME).is_none()
                    || !metadata["c"].is_array()
                {
                    return Err(err(ErrorCode::Syntax, no));
                }
                continue;
            }
            if let Some(value) = source
                .trim()
                .strip_prefix("[language:")
                .and_then(|s| s.strip_suffix(']'))
            {
                language = Some(value);
                continue;
            }
            if source.starts_with('[') && source.split(']').next().is_some_and(|s| s.contains(':'))
            {
                continue;
            }
            let (head, rest) = source
                .strip_prefix('[')
                .and_then(|s| s.split_once(']'))
                .ok_or(err(ErrorCode::Syntax, no))?;
            let nums = numbers(head, 2, no)?;
            let start = nums[0];
            let end = add(start, nums[1], no)?;
            if nums[1] == 0 {
                return Err(err(ErrorCode::Timeline, no));
            }
            let words = words(format, rest, start, end, no)?;
            let full = if words.is_empty() {
                rest.to_owned()
            } else {
                words.iter().map(|w| w.text.as_str()).collect()
            };
            lines.push(Line {
                start_ms: start,
                end_ms: end,
                text: full,
                words,
                translation: None,
                romanization: None,
            });
            if lines.len() > MAX_LINES {
                return Err(err(ErrorCode::Size, no));
            }
        }
        if let Some(language) = language {
            apply_language(&mut lines, language)?;
        }
        lines.sort_by_key(|l| l.start_ms); // stable: translations were mapped by source row
        let doc = Self {
            version: 1,
            format,
            lines,
        };
        doc.validate()?;
        Ok(doc)
    }
    /// QQ crypt=1 is the Folia customized DES-EDE + zlib protocol, not standard 3DES.
    pub fn qrc_encrypted(data: &[u8]) -> Result<Self, Error> {
        if data.len() > MAX_BYTES || data.is_empty() || data.len() % 8 != 0 {
            return Err(err(ErrorCode::Encryption, 0));
        }
        let plain = super::qrc::decrypt(data);
        let decoded = inflate(&plain, true)?;
        let text = std::str::from_utf8(&decoded).map_err(|_| err(ErrorCode::Encoding, 0))?;
        if !text
            .trim_start_matches('\u{feff}')
            .trim_start()
            .starts_with(['[', '<'])
        {
            return Err(err(ErrorCode::Syntax, 0));
        }
        Self::parse(Format::Qrc, &decoded)
    }
    pub fn qrc_hex(text: &str) -> Result<Self, Error> {
        let text = text.trim();
        if text.len() > MAX_BYTES * 2 || text.len() % 2 != 0 || !text.is_ascii() {
            return Err(err(ErrorCode::Encryption, 0));
        }
        let bytes = text
            .as_bytes()
            .chunks_exact(2)
            .map(|c| {
                let a = (c[0] as char).to_digit(16);
                let b = (c[1] as char).to_digit(16);
                a.zip(b)
                    .map(|(a, b)| (a * 16 + b) as u8)
                    .ok_or(err(ErrorCode::Encryption, 0))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Self::qrc_encrypted(&bytes)
    }
    pub fn from_json(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_DOCUMENT_BYTES {
            return Err(err(ErrorCode::Size, 0));
        }
        let value: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|_| err(ErrorCode::Syntax, 0))?;
        if value.get("version").and_then(|v| v.as_u64()) != Some(1) {
            return Err(err(ErrorCode::Version, 0));
        }
        let doc: Self = serde_json::from_value(value).map_err(|_| err(ErrorCode::Syntax, 0))?;
        doc.validate()?;
        Ok(doc)
    }
    pub fn validate(&self) -> Result<(), Error> {
        if self.version != 1 {
            return Err(err(ErrorCode::Version, 0));
        }
        if self.lines.len() > MAX_LINES {
            return Err(err(ErrorCode::Size, 0));
        }
        let mut count = 0;
        let mut previous = 0;
        let mut text_bytes = 0;
        for (i, line) in self.lines.iter().enumerate() {
            if line.start_ms < previous || line.end_ms <= line.start_ms || line.end_ms > MAX_TIME {
                return Err(err(ErrorCode::Timeline, i + 1));
            }
            previous = line.start_ms;
            let mut word_previous = line.start_ms;
            if line.text.len() > 16384 || line.words.len() > 1000 {
                return Err(err(ErrorCode::Size, i + 1));
            }
            for word in &line.words {
                if word.start_ms < word_previous
                    || word.end_ms < word.start_ms
                    || word.end_ms > line.end_ms
                {
                    return Err(err(ErrorCode::Timeline, i + 1));
                }
                word_previous = word.start_ms;
                count += 1;
            }
            if !line.words.is_empty()
                && line
                    .words
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<String>()
                    != line.text
            {
                return Err(err(ErrorCode::Syntax, i + 1));
            }
            if count > MAX_WORDS {
                return Err(err(ErrorCode::Size, i + 1));
            }
            for s in std::iter::once(&line.text)
                .chain(line.translation.iter())
                .chain(line.romanization.iter())
                .chain(line.words.iter().map(|w| &w.text))
            {
                text_bytes += s.len();
            }
            if text_bytes > 4 * MAX_BYTES {
                return Err(err(ErrorCode::Size, i + 1));
            }
            if std::iter::once(&line.text)
                .chain(line.translation.iter())
                .chain(line.romanization.iter())
                .chain(line.words.iter().map(|w| &w.text))
                .any(|s| s.len() > 16384 || s.chars().any(|c| c.is_control() && c != '\t'))
            {
                return Err(err(ErrorCode::Encoding, i + 1));
            }
        }
        Ok(())
    }
    /// Every overlapping line and word is available; no mutable cursor on seek.
    pub fn at_ms(&self, time: u64) -> impl Iterator<Item = &Line> {
        self.lines.iter().filter(move |l| {
            l.start_ms <= time && (time < l.end_ms || l.start_ms == l.end_ms && time == l.start_ms)
        })
    }
    pub fn to_lrc(&self) -> String {
        let mut text = String::new();
        for line in &self.lines {
            for content in std::iter::once(&line.text).chain(line.translation.iter()) {
                let t = line.start_ms;
                text.push_str(&format!(
                    "[{:02}:{:02}.{:03}]{}\n",
                    t / 60000,
                    t / 1000 % 60,
                    t % 1000,
                    content
                ));
            }
            // Explicitly end a line in a gap; equal-time starts are grouped by LRC.
            if !self.lines.iter().any(|other| other.start_ms == line.end_ms) {
                let t = line.end_ms;
                text.push_str(&format!(
                    "[{:02}:{:02}.{:03}]\n",
                    t / 60000,
                    t / 1000 % 60,
                    t % 1000
                ));
            }
        }
        text
    }
}
impl Line {
    pub fn words_at_ms(&self, time: u64) -> impl Iterator<Item = &Word> {
        self.words.iter().filter(move |w| {
            w.start_ms <= time && (time < w.end_ms || w.start_ms == w.end_ms && time == w.start_ms)
        })
    }
}
fn add(a: u64, b: u64, line: usize) -> Result<u64, Error> {
    a.checked_add(b)
        .filter(|n| *n <= MAX_TIME)
        .ok_or(err(ErrorCode::Timeline, line))
}
fn numbers(text: &str, count: usize, line: usize) -> Result<Vec<u64>, Error> {
    let v = text
        .split(',')
        .map(|s| s.parse().map_err(|_| err(ErrorCode::Syntax, line)))
        .collect::<Result<Vec<_>, _>>()?;
    if v.len() != count {
        return Err(err(ErrorCode::Syntax, line));
    }
    Ok(v)
}
fn marker_at(text: &str, open: char) -> Option<usize> {
    text.char_indices().find_map(|(i, c)| {
        (c == open
            && text[i + c.len_utf8()..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit() || matches!(c, '+' | '-')))
        .then_some(i)
    })
}
fn words(format: Format, text: &str, start: u64, end: u64, no: usize) -> Result<Vec<Word>, Error> {
    let (open, close) = if format == Format::Krc {
        ('<', '>')
    } else {
        ('(', ')')
    };
    let Some(first) = marker_at(text, open) else {
        return Ok(vec![]);
    };
    let suffix = format == Format::Qrc && !text[..first].trim().is_empty();
    if !suffix && !text[..first].trim().is_empty() {
        return Err(err(ErrorCode::Syntax, no));
    }
    let mut rest = if suffix { text } else { &text[first..] };
    let mut out = Vec::new();
    while !rest.is_empty() {
        if suffix && rest.trim().is_empty() {
            break;
        }
        let (word, marker, after) = if suffix {
            let at = marker_at(rest, open).ok_or(err(ErrorCode::Syntax, no))?;
            let (marker, after) = rest[at + 1..]
                .split_once(close)
                .ok_or(err(ErrorCode::Syntax, no))?;
            (&rest[..at], marker, after)
        } else {
            let tail = rest.strip_prefix(open).ok_or(err(ErrorCode::Syntax, no))?;
            let (marker, after) = tail.split_once(close).ok_or(err(ErrorCode::Syntax, no))?;
            let at = marker_at(after, open).unwrap_or(after.len());
            (&after[..at], marker, &after[at..])
        };
        let count = marker.split(',').count();
        if (format == Format::Yrc && count != 3)
            || (format != Format::Yrc && !(2..=3).contains(&count))
        {
            return Err(err(ErrorCode::Syntax, no));
        }
        let n = numbers(marker, count, no)?;
        let from = if format == Format::Krc {
            add(start, n[0], no)?
        } else {
            n[0]
        };
        let through = add(from, n[1], no)?;
        if from < start || through > end {
            return Err(err(ErrorCode::Timeline, no));
        }
        out.push(Word {
            start_ms: from,
            end_ms: through,
            text: word.into(),
        });
        if out.len() > 1000 {
            return Err(err(ErrorCode::Size, no));
        }
        rest = after;
    }
    Ok(out)
}
pub(crate) fn inflate(data: &[u8], padded: bool) -> Result<Vec<u8>, Error> {
    let mut out = vec![0; MAX_BYTES + 1];
    let mut d = Decompress::new(true);
    let status = d
        .decompress(data, &mut out, FlushDecompress::Finish)
        .map_err(|_| err(ErrorCode::Compression, 0))?;
    if d.total_out() > MAX_BYTES as u64 {
        return Err(err(ErrorCode::Size, 0));
    }
    if status != Status::StreamEnd {
        return Err(err(ErrorCode::Compression, 0));
    }
    let tail = &data[d.total_in() as usize..];
    if !tail.is_empty() && (!padded || tail.len() > 7 || tail.iter().any(|b| *b != 0)) {
        return Err(err(ErrorCode::Compression, 0));
    }
    out.truncate(d.total_out() as usize);
    Ok(out)
}
fn xml_content(text: &str) -> Result<String, Error> {
    use quick_xml::{events::Event, Reader};
    let mut reader = Reader::from_str(text);
    let mut content = None;
    let mut depth = 0usize;
    let mut roots = 0;
    let mut nodes = 0;
    loop {
        let event = reader.read_event().map_err(|_| err(ErrorCode::Xml, 0))?;
        let is_start = matches!(event, Event::Start(_));
        match event {
            Event::DocType(_) => return Err(err(ErrorCode::Xml, 0)),
            Event::Start(e) | Event::Empty(e) => {
                nodes += 1;
                if nodes > 64 || depth >= 16 {
                    return Err(err(ErrorCode::Xml, 0));
                }
                if depth == 0 {
                    roots += 1;
                    if roots > 1 {
                        return Err(err(ErrorCode::Xml, 0));
                    }
                }
                for a in e.attributes() {
                    let a = a.map_err(|_| err(ErrorCode::Xml, 0))?;
                    if a.key.as_ref() == b"LyricContent" {
                        if content.is_some() {
                            return Err(err(ErrorCode::Xml, 0));
                        }
                        content = Some(
                            a.decode_and_unescape_value(reader.decoder())
                                .map_err(|_| err(ErrorCode::Xml, 0))?
                                .into_owned(),
                        );
                    }
                }
                if is_start {
                    depth += 1;
                }
            }
            Event::End(_) => {
                if depth == 0 {
                    return Err(err(ErrorCode::Xml, 0));
                }
                depth -= 1;
            }
            Event::Text(e) if depth == 0 && e.as_ref().iter().any(|b| !b.is_ascii_whitespace()) => {
                return Err(err(ErrorCode::Xml, 0))
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if roots != 1 || depth != 0 {
        return Err(err(ErrorCode::Xml, 0));
    }
    content.ok_or(err(ErrorCode::Xml, 0))
}

fn apply_language(lines: &mut [Line], data: &str) -> Result<(), Error> {
    let bytes = STANDARD
        .decode(data)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(data))
        .map_err(|_| err(ErrorCode::Syntax, 0))?;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| err(ErrorCode::Syntax, 0))?;
    let content = value["content"]
        .as_array()
        .ok_or(err(ErrorCode::Syntax, 0))?;
    for block in content {
        let kind = block["type"].as_u64().ok_or(err(ErrorCode::Syntax, 0))?;
        if kind > 1 {
            continue;
        }
        let rows = block["lyricContent"]
            .as_array()
            .ok_or(err(ErrorCode::Syntax, 0))?;
        if rows.len() != lines.len() {
            return Err(err(ErrorCode::Timeline, 0));
        }
        for (line, row) in lines.iter_mut().zip(rows) {
            let values = row.as_array().ok_or(err(ErrorCode::Syntax, 0))?;
            let words = values
                .iter()
                .map(|v| v.as_str().ok_or(err(ErrorCode::Syntax, 0)))
                .collect::<Result<Vec<_>, _>>()?;
            let value = words.join(if kind == 0 { " " } else { "" });
            if kind == 1 {
                line.translation = Some(value);
            } else {
                line.romanization = Some(value);
            }
        }
    }
    Ok(())
}
/// Deterministic priority: yrc, qrc, krc, lrc. An existing damaged preferred
/// sidecar is an error, rather than silent fallback to a different format.
pub fn load(track: &Path) -> Result<Option<Document>, Error> {
    crate::validate_local_path(track).map_err(|_| err(ErrorCode::Io, 0))?;
    crate::check_local_drive(track).map_err(|_| err(ErrorCode::Io, 0))?;
    for (extension, format) in [
        ("lyrics-v1.json", None),
        ("yrc", Some(Format::Yrc)),
        ("qrc", Some(Format::Qrc)),
        ("krc", Some(Format::Krc)),
    ] {
        let path = track.with_extension(extension);
        let resolved = match std::fs::canonicalize(&path) {
            Ok(p) => p,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(err(ErrorCode::Io, 0)),
        };
        crate::validate_local_path(&resolved).map_err(|_| err(ErrorCode::Io, 0))?;
        crate::check_local_drive(&resolved).map_err(|_| err(ErrorCode::Io, 0))?;
        let file = std::fs::File::open(resolved).map_err(|_| err(ErrorCode::Io, 0))?;
        if !file
            .metadata()
            .map_err(|_| err(ErrorCode::Io, 0))?
            .is_file()
        {
            return Err(err(ErrorCode::Io, 0));
        }
        let mut bytes = Vec::new();
        file.take(if format.is_some() {
            MAX_BYTES as u64 + 1
        } else {
            MAX_DOCUMENT_BYTES as u64 + 1
        })
        .read_to_end(&mut bytes)
        .map_err(|_| err(ErrorCode::Io, 0))?;
        return match format {
            Some(format) => Document::parse(format, &bytes),
            None => Document::from_json(&bytes),
        }
        .map(Some);
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn absolute_relative_and_suffix_word_times() {
        for (format, text) in [
            (Format::Yrc, "[1000,600](1000,200,0)春(1200,400,0)天"),
            (Format::Krc, "[1000,600]<0,200,0>春<200,400,0>天"),
            (Format::Qrc, "[1000,600]春(1000,200)天(1200,400)"),
            (Format::Qrc, "[1000,600](1000,200)春(1200,400)天"),
        ] {
            let d = Document::parse(format, text.as_bytes()).unwrap();
            assert_eq!(d.lines[0].text, "春天");
            assert_eq!(
                d.at_ms(1200)
                    .next()
                    .unwrap()
                    .words_at_ms(1200)
                    .next()
                    .unwrap()
                    .text,
                "天"
            );
            assert_eq!(d.at_ms(1600).count(), 0);
            assert_eq!(d.at_ms(1100).count(), 1);
        }
    }
    #[test]
    fn krc_zlib_and_translation_before_stable_sort() {
        let language =
            STANDARD.encode(br#"{"content":[{"type":1,"lyricContent":[["late"],["early"]]}]}"#);
        let text = format!("[language:{language}]\n[2000,100]<0,100,0>B\n[1000,100]<0,100,0>A");
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(text.as_bytes()).unwrap();
        let key = [
            64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105,
        ];
        let mut krc = b"krc1".to_vec();
        krc.extend(
            z.finish()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(i, b)| b ^ key[i % 16]),
        );
        let d = Document::parse(Format::Krc, &krc).unwrap();
        assert_eq!(d.lines[0].translation.as_deref(), Some("early"));
        krc.pop();
        assert_eq!(
            Document::parse(Format::Krc, &krc).unwrap_err().code,
            ErrorCode::Compression
        );
    }
    #[test]
    fn explicit_errors_versions_encoding_timeline_xml_and_limits() {
        for (format, data, code) in [
            (Format::Krc, b"krc2junk".as_slice(), ErrorCode::Version),
            (Format::Yrc, b"[0,10](20,1,0)x", ErrorCode::Timeline),
            (Format::Yrc, b"[0,10](0,1)x", ErrorCode::Syntax),
            (
                Format::Qrc,
                b"<!DOCTYPE q SYSTEM 'file:///c:/x'><q/>",
                ErrorCode::Xml,
            ),
            (
                Format::Qrc,
                b"<q LyricContent='x'/><q LyricContent='y'/>",
                ErrorCode::Xml,
            ),
            (Format::Yrc, b"\xff", ErrorCode::Encoding),
        ] {
            assert_eq!(Document::parse(format, data).unwrap_err().code, code);
        }
        assert_eq!(
            Document::from_json(br#"{"version":2}"#).unwrap_err().code,
            ErrorCode::Version
        );
        assert_eq!(
            Document::qrc_hex("abc").unwrap_err().code,
            ErrorCode::Encryption
        );
        assert_eq!(
            Document::parse(Format::Yrc, &vec![b'x'; MAX_BYTES + 1])
                .unwrap_err()
                .code,
            ErrorCode::Size
        );
    }
    #[test]
    fn qrc_xml_entities_roundtrip_and_corruption() {
        let d = Document::parse(
            Format::Qrc,
            b"<QrcInfos><Lyric_1 LyricContent=\"[0,100]a&amp;b(0,100)\"/></QrcInfos>",
        )
        .unwrap();
        assert_eq!(d.lines[0].text, "a&b");
        let json = serde_json::to_vec(&d).unwrap();
        assert_eq!(Document::from_json(&json).unwrap(), d);
        let q = include_bytes!("../tests/fixtures/owned.qrc.enc");
        assert_eq!(
            Document::qrc_encrypted(q).unwrap().lines[0].text,
            "owned QA"
        );
        let mut bad = q.to_vec();
        bad[0] ^= 1;
        assert!(Document::qrc_encrypted(&bad).is_err());
    }
    #[test]
    fn metadata_zero_words_gaps_and_decompression_bounds() {
        let d=Document::parse(Format::Yrc,b"{\"t\":0,\"c\":[{\"tx\":\"composer\"}]}\n[1000,100](1000,0,0)a(1000,100,0)b\n[2000,100]line only").unwrap();
        assert_eq!(d.lines[0].words.len(), 2);
        assert_eq!(d.at_ms(1000).next().unwrap().words_at_ms(1000).count(), 2);
        assert_eq!(d.at_ms(1200).count(), 0);
        assert!(d.lines[1].words.is_empty());
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&vec![b'A'; MAX_BYTES + 2]).unwrap();
        assert_eq!(
            inflate(&z.finish().unwrap(), false).unwrap_err().code,
            ErrorCode::Size
        );
        assert_eq!(
            Document::parse(Format::Qrc, b"<q LyricContent='[0,1]x(0,1)'/><other/>")
                .unwrap_err()
                .code,
            ErrorCode::Xml
        );
        let q = include_bytes!("../tests/fixtures/owned.qrc.enc");
        let hex = q.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(
            Document::parse(Format::Qrc, hex.as_bytes()).unwrap().lines[0].text,
            "owned QA"
        );
    }
    #[test]
    fn literal_punctuation_and_optional_krc_marker_field() {
        let yrc = Document::parse(Format::Yrc, b"[0,100] (0,100,0)hello (world) ").unwrap();
        assert_eq!(yrc.lines[0].text, "hello (world) ");
        let krc = Document::parse(Format::Krc, b"[1000,100]<0,100>hello <world>").unwrap();
        assert_eq!(krc.lines[0].text, "hello <world>");
        let qrc = Document::parse(Format::Qrc, b"[0,100]hello (live)(0,100)  ").unwrap();
        assert_eq!(qrc.lines[0].text, "hello (live)");
    }
    #[test]
    fn original_krc_reference_fixture_and_truncated_encrypted_input() {
        let input = include_bytes!("../tests/fixtures/owned.krc");
        let d = Document::parse(Format::Krc, input).unwrap();
        assert_eq!(d.lines[0].text, "owned KRC");
        assert_eq!(d.lines[0].words[1].start_ms, 500);
        let encrypted = include_bytes!("../tests/fixtures/owned.qrc.enc");
        assert_eq!(
            Document::qrc_encrypted(&encrypted[..encrypted.len() - 1])
                .unwrap_err()
                .code,
            ErrorCode::Encryption
        );
    }
}
