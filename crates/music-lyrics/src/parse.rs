use super::*;
use std::borrow::Cow;

pub(super) fn parse(bytes: &[u8], requested: Option<Encoding>) -> Result<Lyrics, LyricsError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(limit_error(Limit::InputBytes, None));
    }
    let (text, encoding) = decode(bytes, requested)?;
    if text.len() > MAX_DECODED_BYTES {
        return Err(limit_error(Limit::DecodedBytes, None));
    }
    if text.contains('\0') {
        return Err(LyricsError::EmbeddedNul);
    }
    let mut lyrics = Lyrics {
        cues: Vec::new(),
        encoding,
        offset_ms: 0,
        diagnostics: Vec::new(),
        suppressed_diagnostics: 0,
    };
    for (index, line) in source_lines(&text).enumerate() {
        let number = index + 1;
        if number > MAX_SOURCE_LINES {
            return Err(limit_error(Limit::SourceLines, Some(number)));
        }
        if line.len() > MAX_LINE_BYTES {
            return Err(limit_error(Limit::LineBytes, Some(number)));
        }
        parse_line(line, number, &mut lyrics)?;
    }
    for cue in &mut lyrics.cues {
        cue.start_ms = cue.timestamp_ms + lyrics.offset_ms;
    }
    // 稳定排序：同时间的源行次序、同一行重复标签次序都保留。
    lyrics.cues.sort_by_key(|cue| cue.start_ms);
    Ok(lyrics)
}

fn decode(
    bytes: &[u8],
    requested: Option<Encoding>,
) -> Result<(Cow<'_, str>, Encoding), LyricsError> {
    // 先判断 UTF-32，避免 FF FE 00 00 被当成 UTF-16 LE。
    if bytes.starts_with(&[0xff, 0xfe, 0, 0]) || bytes.starts_with(&[0, 0, 0xfe, 0xff]) {
        return Err(LyricsError::UnsupportedBom);
    }
    let (bom, skip) = if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        (Some(Encoding::Utf8), 3)
    } else if bytes.starts_with(&[0xff, 0xfe]) {
        (Some(Encoding::Utf16Le), 2)
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        (Some(Encoding::Utf16Be), 2)
    } else {
        (None, 0)
    };
    if let (Some(requested), Some(bom)) = (requested, bom) {
        if requested != bom {
            return Err(LyricsError::EncodingMismatch { requested, bom });
        }
    }
    let encoding = bom.or(requested).unwrap_or(Encoding::Utf8);
    let bytes = &bytes[skip..];
    let text = match encoding {
        Encoding::Utf8 => Cow::Borrowed(
            std::str::from_utf8(bytes).map_err(|_| LyricsError::InvalidEncoding(encoding))?,
        ),
        Encoding::Utf16Le | Encoding::Utf16Be => {
            if bytes.len() % 2 != 0 {
                return Err(LyricsError::InvalidEncoding(encoding));
            }
            let words = bytes.chunks_exact(2).map(|pair| match encoding {
                Encoding::Utf16Le => u16::from_le_bytes([pair[0], pair[1]]),
                _ => u16::from_be_bytes([pair[0], pair[1]]),
            });
            let mut decoded = String::new();
            for character in char::decode_utf16(words) {
                let character = character.map_err(|_| LyricsError::InvalidEncoding(encoding))?;
                if decoded.len() + character.len_utf8() > MAX_DECODED_BYTES {
                    return Err(limit_error(Limit::DecodedBytes, None));
                }
                decoded.push(character);
            }
            Cow::Owned(decoded)
        }
    };
    Ok((text, encoding))
}

fn source_lines(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let Some(end) = text.find(['\r', '\n']) else {
            let line = text;
            text = "";
            return Some(line);
        };
        let line = &text[..end];
        let skip = if text[end..].starts_with("\r\n") {
            2
        } else {
            1
        };
        text = &text[end + skip..];
        Some(line)
    })
}

fn parse_line(line: &str, number: usize, lyrics: &mut Lyrics) -> Result<(), LyricsError> {
    if line.chars().any(|c| c.is_control() && c != '\t') {
        issue(lyrics, number, DiagnosticKind::ControlCharacter);
        return Ok(());
    }
    let mut rest = line.trim();
    if rest.is_empty() {
        return Ok(());
    }
    let mut times = Vec::new();
    let mut tags = 0;
    let mut metadata = false;
    let mut invalid = false;
    while let Some(after_open) = rest.strip_prefix('[') {
        let Some(end) = after_open.find(']') else {
            issue(lyrics, number, DiagnosticKind::UnclosedTag);
            return Ok(());
        };
        let tag = after_open[..end].trim();
        // 在时间标签后的 [副歌] 一类未知方括号文本属于歌词本身。
        let time_like = tag.as_bytes().first().is_some_and(u8::is_ascii_digit);
        let (name, value) = tag.split_once(':').unwrap_or((tag, ""));
        let offset = name.eq_ignore_ascii_case("offset");
        let known_metadata = ["ar", "ti", "al", "by", "re", "ve", "length"]
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known));
        if !time_like && !offset && !known_metadata && !times.is_empty() {
            break;
        }
        if tags == MAX_TAGS_PER_LINE {
            return Err(limit_error(Limit::TagsPerLine, Some(number)));
        }
        let tag_index = tags;
        tags += 1;
        rest = after_open[end + 1..].trim_start();
        if time_like {
            match timestamp(tag) {
                Some(time) => times.push((time, tag_index)),
                None => {
                    invalid = true;
                    issue(lyrics, number, DiagnosticKind::InvalidTimestamp);
                }
            }
        } else if offset {
            metadata = true;
            match parse_offset(value) {
                Some(value) if tag.contains(':') => lyrics.offset_ms = value,
                _ => issue(lyrics, number, DiagnosticKind::InvalidOffset),
            }
        } else if known_metadata {
            metadata = true;
        } else {
            invalid = true;
            issue(lyrics, number, DiagnosticKind::UnknownTag);
        }
    }
    if times.is_empty() {
        if !rest.is_empty() && !metadata && !invalid {
            issue(lyrics, number, DiagnosticKind::UntimedText);
        }
        return Ok(());
    }
    if lyrics.cues.len() + times.len() > MAX_CUES {
        return Err(limit_error(Limit::Cues, Some(number)));
    }
    let text: Arc<str> = Arc::from(rest.trim());
    lyrics
        .cues
        .extend(times.into_iter().map(|(time, tag_index)| Cue {
            timestamp_ms: time,
            start_ms: time,
            source_line: number,
            tag_index,
            text: text.clone(),
        }));
    Ok(())
}

fn timestamp(tag: &str) -> Option<i64> {
    let (minutes, rest) = tag.split_once(':')?;
    if !(1..=4).contains(&minutes.len()) {
        return None;
    }
    let minutes = decimal(minutes)?;
    let (seconds, fraction) = rest
        .split_once(['.', ':'])
        .map_or((rest, None), |(seconds, fraction)| {
            (seconds, Some(fraction))
        });
    if seconds.len() != 2 {
        return None;
    }
    let seconds = decimal(seconds)?;
    if seconds > 59 {
        return None;
    }
    let millis = match fraction {
        None => 0,
        Some(fraction) => {
            let multiplier = match fraction.len() {
                1 => 100,
                2 => 10,
                3 => 1,
                _ => return None,
            };
            decimal(fraction)? * multiplier
        }
    };
    Some(minutes * 60_000 + seconds * 1000 + millis)
}

fn parse_offset(value: &str) -> Option<i64> {
    let value = value.trim();
    let (sign, digits) = if let Some(digits) = value.strip_prefix('-') {
        (-1, digits)
    } else {
        (1, value.strip_prefix('+').unwrap_or(value))
    };
    let value = decimal(digits)?;
    (value <= MAX_OFFSET_MS).then_some(sign * value)
}

fn decimal(value: &str) -> Option<i64> {
    if value.is_empty() {
        return None;
    }
    value.bytes().try_fold(0i64, |total, byte| {
        if !byte.is_ascii_digit() {
            return None;
        }
        total.checked_mul(10)?.checked_add((byte - b'0') as i64)
    })
}

fn issue(lyrics: &mut Lyrics, line: usize, kind: DiagnosticKind) {
    if lyrics.diagnostics.len() < MAX_DIAGNOSTICS {
        lyrics.diagnostics.push(Diagnostic { line, kind });
    } else {
        lyrics.suppressed_diagnostics += 1;
    }
}
