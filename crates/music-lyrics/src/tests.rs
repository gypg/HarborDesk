use super::*;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "harbor-music-lyrics-test-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn same_name_sidecar_replaces_last_extension_and_never_touches_audio() {
    let dir = TestDir::new();
    let track = dir.file("歌曲.mix.flac");
    fs::write(&track, b"media fixture must remain intact").unwrap();
    let original = fs::read(&track).unwrap();
    let sidecar = sidecar_for_track(&track).unwrap();
    assert_eq!(sidecar.file_name().unwrap(), "歌曲.mix.lrc");
    assert!(matches!(
        load_for_track(&track).unwrap(),
        TrackLyrics::Missing { .. }
    ));

    fs::write(&sidecar, b"[00:00.5]local lyric").unwrap();
    let TrackLyrics::Loaded {
        sidecar: loaded,
        lyrics,
    } = load_for_track(&track).unwrap()
    else {
        panic!("existing same-name LRC should load");
    };
    assert_eq!(loaded, sidecar);
    assert_eq!(lyrics.cues()[0].text(), "local lyric");
    assert_eq!(fs::read(&track).unwrap(), original);
}

#[test]
fn path_resolution_requires_an_absolute_local_track_and_lrc_file() {
    assert_eq!(
        sidecar_for_track(Path::new("relative/song.mp3")),
        Err(LyricsError::InvalidTrackPath)
    );
    #[cfg(windows)]
    assert_eq!(
        sidecar_for_track(Path::new(r"\\server\share\song.mp3")),
        Err(LyricsError::NonLocalPath)
    );
    #[cfg(not(windows))]
    assert_eq!(
        sidecar_for_track(Path::new("//server/share/song.mp3")),
        Err(LyricsError::NonLocalPath)
    );

    let dir = TestDir::new();
    let track = dir.file("directory-sidecar.mp3");
    fs::write(&track, b"audio").unwrap();
    fs::create_dir(sidecar_for_track(&track).unwrap()).unwrap();
    assert_eq!(load_for_track(&track), Err(LyricsError::NotRegularFile));
}

#[test]
fn utf8_plain_and_bom_and_explicit_utf16_le_be_decode() {
    let plain = Lyrics::parse("[00:01.2]你好".as_bytes()).unwrap();
    assert_eq!(plain.encoding(), Encoding::Utf8);
    assert_eq!(plain.cues()[0].start_ms(), 1200);
    assert_eq!(plain.cues()[0].text(), "你好");

    let mut utf8_bom = vec![0xef, 0xbb, 0xbf];
    utf8_bom.extend_from_slice("[00:01.23]é".as_bytes());
    assert_eq!(Lyrics::parse(&utf8_bom).unwrap().cues()[0].text(), "é");

    for (encoding, bom, endian) in [
        (
            Encoding::Utf16Le,
            vec![0xff, 0xfe],
            u16::to_le_bytes as fn(u16) -> [u8; 2],
        ),
        (Encoding::Utf16Be, vec![0xfe, 0xff], u16::to_be_bytes),
    ] {
        let content = "[00:02.05]多字歌词";
        let mut bytes = bom;
        for unit in content.encode_utf16() {
            bytes.extend_from_slice(&endian(unit));
        }
        let decoded = Lyrics::parse(&bytes).unwrap();
        assert_eq!(decoded.encoding(), encoding);
        assert_eq!(decoded.cues()[0].start_ms(), 2050);
        assert_eq!(decoded.cues()[0].text(), "多字歌词");
        assert_eq!(
            Lyrics::parse_as(&bytes[2..], encoding).unwrap().cues()[0].text(),
            "多字歌词"
        );
    }
}

#[test]
fn strict_encoding_errors_utf32_bom_and_mismatch_are_reported() {
    assert_eq!(
        Lyrics::parse(&[0xff, 0xfe, 0, 0, b'x', 0, 0, 0]),
        Err(LyricsError::UnsupportedBom)
    );
    assert!(matches!(
        Lyrics::parse(&[0xff, 0xfe, b'[']),
        Err(LyricsError::InvalidEncoding(Encoding::Utf16Le))
    ));
    assert_eq!(
        Lyrics::parse_as(&[0xef, 0xbb, 0xbf, b'x'], Encoding::Utf16Le),
        Err(LyricsError::EncodingMismatch {
            requested: Encoding::Utf16Le,
            bom: Encoding::Utf8,
        })
    );
    assert_eq!(
        Lyrics::parse_as(&[b'[', 0, b'x'], Encoding::Utf16Le),
        Err(LyricsError::InvalidEncoding(Encoding::Utf16Le))
    );
    assert_eq!(
        Lyrics::parse(b"[00:01]\0text"),
        Err(LyricsError::EmbeddedNul)
    );
}

#[test]
fn offsets_have_explicit_sign_and_are_applied_to_every_timestamp_once() {
    let positive =
        Lyrics::parse(b"[00:00.50]early\n[offset:+1000]\n[00:02.00]later\n[offset:+500]").unwrap();
    // 正 offset 延后 cue；多个 metadata 行采用最后一个有效值，全局只应用一次。
    assert_eq!(positive.offset_ms(), 500);
    assert_eq!(positive.cues()[0].start_ms(), 1000);
    assert_eq!(positive.cues()[1].start_ms(), 2500);

    let negative = Lyrics::parse(b"[offset:-250]\n[00:01.00]later").unwrap();
    assert_eq!(negative.offset_ms(), -250);
    assert_eq!(negative.cues()[0].timestamp_ms(), 1000);
    assert_eq!(negative.cues()[0].start_ms(), 750);

    let zero = Lyrics::parse(b"[offset:0]\n[00:00.01]one hundredth").unwrap();
    assert_eq!(zero.cues()[0].start_ms(), 10);
    assert_eq!(
        Lyrics::parse(b"[offset:86400001]\n[00:01]x")
            .unwrap()
            .offset_ms(),
        0
    );
    assert_eq!(
        Lyrics::parse(b"[offset:999999999999999999999999999999]\n[00:01]x")
            .unwrap()
            .offset_ms(),
        0
    );
}

#[test]
fn duplicate_tags_stable_sort_line_numbers_and_single_line_selection() {
    let lyrics =
        Lyrics::parse(b"[00:02.00][00:01.25][00:02.00]triple\r\n[00:01.25]translation\n[00:03]end")
            .unwrap();
    let cues = lyrics.cues();
    assert_eq!(cues.len(), 5);
    assert_eq!(
        cues.iter().map(Cue::start_ms).collect::<Vec<_>>(),
        [1250, 1250, 2000, 2000, 3000]
    );
    assert_eq!(
        cues.iter()
            .map(|cue| (cue.source_line(), cue.tag_index(), cue.text()))
            .collect::<Vec<_>>(),
        [
            (1, 1, "triple"),
            (2, 0, "translation"),
            (1, 0, "triple"),
            (1, 2, "triple"),
            (3, 0, "end"),
        ]
    );

    let before = lyrics.at_ms(1249);
    assert!(before.current.is_empty());
    assert_eq!(before.next.len(), 2);
    assert_eq!(before.display_lines().len(), 2);
    assert_eq!(before.next_change(), Some(Duration::from_millis(1250)));
    let exact = lyrics.at_ms(1250);
    assert_eq!(exact.current.len(), 2);
    assert_eq!(exact.current_line().unwrap().text(), "triple");
    assert_eq!(exact.next_line().unwrap().text(), "triple");
    let after_seek = lyrics.at_ms(3000);
    assert_eq!(after_seek.current.len(), 1);
    assert!(after_seek.next.is_empty());
    // A backwards seek is a fresh binary search, not a sticky forward-only cursor.
    assert_eq!(lyrics.at_ms(1250).current.len(), 2);
    assert_eq!(lyrics.at_ms(1249).current.len(), 0);
}

#[test]
fn malformed_lines_skip_individually_and_empty_timed_line_clears_display() {
    let lyrics = Lyrics::parse(
        b"\n[ar:artist]\nfree text\n[00:99]bad seconds\n[00:01.1234]too precise\n[broken\n[00:01]good\n[00:02]",
    )
    .unwrap();
    assert_eq!(lyrics.cues().len(), 2);
    assert_eq!(lyrics.cues()[0].source_line(), 7);
    assert_eq!(lyrics.cues()[1].text(), "");
    assert!(lyrics
        .diagnostics()
        .iter()
        .any(|d| { d.line == 4 && d.kind == DiagnosticKind::InvalidTimestamp }));
    assert!(lyrics
        .diagnostics()
        .iter()
        .any(|d| { d.line == 5 && d.kind == DiagnosticKind::InvalidTimestamp }));
    assert!(lyrics
        .diagnostics()
        .iter()
        .any(|d| { d.line == 6 && d.kind == DiagnosticKind::UnclosedTag }));
    assert_eq!(lyrics.diagnostics().len(), 4);
    assert_eq!(lyrics.at_ms(1000).current_line().unwrap().text(), "good");
    assert_eq!(lyrics.at_ms(2000).display_lines()[0].text(), "");
}

#[test]
fn garbage_and_empty_files_are_loaded_empty_without_fabricated_lyrics() {
    for input in [
        b"".as_slice(),
        b"[ti:title]\nwords without timestamps".as_slice(),
    ] {
        let parsed = Lyrics::parse(input).unwrap();
        assert!(parsed.is_empty());
        assert!(parsed.at_ms(u64::MAX).current.is_empty());
    }
    let parsed = Lyrics::parse(b"[00:01]good\n[not-time]garbage\n[00:02]also good").unwrap();
    assert_eq!(parsed.cues().len(), 2);
}

#[test]
fn every_untrusted_input_dimension_has_a_small_explicit_limit() {
    assert!(matches!(
        Lyrics::parse(&vec![b' '; MAX_INPUT_BYTES + 1]),
        Err(LyricsError::LimitExceeded {
            limit: Limit::InputBytes,
            ..
        })
    ));
    assert!(matches!(
        Lyrics::parse(&format!("[ar:{}]", "x".repeat(MAX_LINE_BYTES)).into_bytes()),
        Err(LyricsError::LimitExceeded {
            limit: Limit::LineBytes,
            line: Some(1)
        })
    ));
    assert!(matches!(
        Lyrics::parse(&format!("{}x", "[00:01]".repeat(MAX_TAGS_PER_LINE + 1)).into_bytes()),
        Err(LyricsError::LimitExceeded {
            limit: Limit::TagsPerLine,
            line: Some(1)
        })
    ));
    let too_many_lines = format!("{}\n[ar:a]", "[ar:a]\n".repeat(MAX_SOURCE_LINES));
    assert!(matches!(
        Lyrics::parse(too_many_lines.as_bytes()),
        Err(LyricsError::LimitExceeded {
            limit: Limit::SourceLines,
            ..
        })
    ));
    let cue_line = format!("{}x\n", "[00:01]".repeat(MAX_TAGS_PER_LINE));
    let too_many_cues = cue_line.repeat(MAX_CUES / MAX_TAGS_PER_LINE + 1);
    assert!(matches!(
        Lyrics::parse(too_many_cues.as_bytes()),
        Err(LyricsError::LimitExceeded {
            limit: Limit::Cues,
            ..
        })
    ));
    let mut utf16_over_decoded_limit = Vec::with_capacity(MAX_DECODED_BYTES / 3 * 2 + 2);
    for _ in 0..(MAX_DECODED_BYTES / 3 + 1) {
        utf16_over_decoded_limit.extend_from_slice(&[0x08, 0x00]);
    }
    assert!(utf16_over_decoded_limit.len() < MAX_INPUT_BYTES);
    assert!(matches!(
        Lyrics::parse_as(&utf16_over_decoded_limit, Encoding::Utf16Be),
        Err(LyricsError::LimitExceeded {
            limit: Limit::DecodedBytes,
            ..
        })
    ));
}

#[test]
fn excessive_diagnostics_are_bounded_and_counted() {
    let input = "[oops]\n".repeat(MAX_DIAGNOSTICS + 10);
    let lyrics = Lyrics::parse(input.as_bytes()).unwrap();
    assert_eq!(lyrics.diagnostics().len(), MAX_DIAGNOSTICS);
    assert_eq!(lyrics.suppressed_diagnostics(), 10);
}

#[test]
fn sidecar_load_is_bounded_and_reads_only_the_lrc_file() {
    let dir = TestDir::new();
    let track = dir.file("track.mp3");
    fs::write(&track, b"untouched media").unwrap();
    let sidecar = sidecar_for_track(&track).unwrap();
    fs::write(&sidecar, vec![b' '; MAX_INPUT_BYTES + 1]).unwrap();
    assert!(matches!(
        load_for_track(&track),
        Err(LyricsError::LimitExceeded {
            limit: Limit::InputBytes,
            ..
        })
    ));
    assert_eq!(fs::read(&track).unwrap(), b"untouched media");
}

#[test]
fn metadata_tags_and_timestamp_shaped_errors_have_explicit_results() {
    let lyrics = Lyrics::parse(
        b"[ar:Artist]\n[ti:Title]\n[al:Album]\n[by:Writer]\n[re:Editor]\n[ve:1]\n[length:00:10]\n[00:00.01]ok",
    )
    .unwrap();
    assert_eq!(lyrics.cues().len(), 1);
    assert_eq!(lyrics.cues()[0].start_ms(), 10);
    assert!(lyrics.diagnostics().is_empty());

    let boundary = Lyrics::parse(b"[9999:59.999]last supported time").unwrap();
    assert_eq!(boundary.cues()[0].timestamp_ms(), MAX_TIMESTAMP_MS);

    for malformed in [
        b"[00:60]bad".as_slice(),
        b"[10000:00]too many minute digits".as_slice(),
        b"[00:01.1234]four fraction digits".as_slice(),
        b"[00:1]single second digit".as_slice(),
    ] {
        let lyrics = Lyrics::parse(malformed).unwrap();
        assert!(lyrics.is_empty(), "{malformed:?}");
        assert_eq!(
            lyrics.diagnostics()[0].kind,
            DiagnosticKind::InvalidTimestamp
        );
    }
}
