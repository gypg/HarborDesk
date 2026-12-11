use harbor_update_catalog::{
    evaluate, Assessment, Catalog, Error, Version, CHANNEL, MAX_CATALOG_BYTES, REPOSITORY,
    SCHEMA_VERSION,
};
use serde_json::{json, Value};

const FIXTURE: &[u8] = include_bytes!("fixtures/candidate-v1.json");
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const PORTABLE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SOURCE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const FIELDS: [&str; 7] = [
    "schema",
    "repository",
    "channel",
    "version",
    "artifact_commit",
    "portable_sha256",
    "source_sha256",
];

fn document() -> Value {
    serde_json::from_slice(FIXTURE).unwrap()
}

fn changed(field: &str, value: Value) -> Vec<u8> {
    let mut doc = document();
    doc[field] = value;
    serde_json::to_vec(&doc).unwrap()
}

#[test]
fn parses_exact_v1_and_exposes_validated_metadata() {
    let catalog = Catalog::parse(FIXTURE).unwrap();
    assert_eq!(SCHEMA_VERSION, 1);
    assert_eq!(REPOSITORY, "gypg/HarborDesk");
    assert_eq!(CHANNEL, "candidate");
    assert_eq!(catalog.version().to_string(), "0.6.0-preview.24");
    assert_eq!(catalog.artifact_commit(), COMMIT);
    assert_eq!(catalog.portable_sha256(), PORTABLE);
    assert_eq!(catalog.source_sha256(), SOURCE);
}

#[test]
fn accepts_key_order_json_whitespace_and_decoded_exact_strings() {
    let doc = document();
    let entries: Vec<String> = FIELDS
        .iter()
        .rev()
        .map(|field| format!("\"{field}\":{}", doc[field]))
        .collect();
    let reordered = format!(" \r\n\t{{{}}}\t\n", entries.join(","));
    let escaped = reordered
        .replace("\"schema\"", "\"sch\\u0065ma\"")
        .replace("gypg/HarborDesk", "gypg\\/HarborDesk")
        .replace("preview.24", "preview.\\u00324");
    assert_eq!(Catalog::parse(escaped.as_bytes()), Catalog::parse(FIXTURE));
}

#[test]
fn normalizes_only_valid_ascii_hex_case() {
    let mut doc = document();
    for field in ["artifact_commit", "portable_sha256", "source_sha256"] {
        doc[field] = Value::String(doc[field].as_str().unwrap().to_uppercase());
    }
    let upper = Catalog::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
    assert_eq!(upper, Catalog::parse(FIXTURE).unwrap());
}

#[test]
fn every_required_field_is_required_even_for_an_old_catalog() {
    for field in FIELDS {
        let mut doc = document();
        doc.as_object_mut().unwrap().remove(field);
        let bytes = serde_json::to_vec(&doc).unwrap();
        assert_eq!(Catalog::parse(&bytes), Err(Error::InvalidJson), "{field}");
        assert_eq!(
            evaluate(&bytes, "0.6.0-preview.99"),
            Err(Error::InvalidJson)
        );
    }
}

#[test]
fn rejects_unknown_fields_including_arbitrary_urls_and_commands() {
    for (field, value) in [
        ("downloadUrl", json!("https://example.invalid/app.zip")),
        (
            "portable_url",
            json!("https://raw.githubusercontent.com/gypg/HarborDesk/main/a.zip"),
        ),
        ("source_url", json!("file:///private/source.zip")),
        ("command", json!("not-a-command-to-execute")),
        ("arguments", json!(["arbitrary"])),
        ("notes", json!("unrecognized text")),
        ("Schema", json!(1)),
        ("future", json!({"schema": 2})),
    ] {
        let bytes = changed(field, value);
        for current in ["0.6.0-preview.23", "0.6.0-preview.24", "0.6.0-preview.99"] {
            assert_eq!(
                evaluate(&bytes, current),
                Err(Error::InvalidJson),
                "{field}"
            );
        }
    }
}

#[test]
fn rejects_duplicates_before_either_value_can_override_the_other() {
    let doc = document();
    let original = serde_json::to_string(&doc).unwrap();
    for field in FIELDS {
        let duplicate = format!("{{\"{field}\":{},{}", doc[field], &original[1..]);
        assert_eq!(
            Catalog::parse(duplicate.as_bytes()),
            Err(Error::InvalidJson),
            "{field}"
        );
    }
    for duplicate in [
        r#""version":"0.6.0-preview.1""#,
        r#""version":"0.6.0-preview.999""#,
        r#""sch\u0065ma":1"#,
        r#""repos\u0069tory":"gypg/HarborDesk""#,
        r#""\u0076ersion":"0.6.0-preview.24""#,
    ] {
        let duplicate = format!("{{{duplicate},{}", &original[1..]);
        assert_eq!(
            Catalog::parse(duplicate.as_bytes()),
            Err(Error::InvalidJson)
        );
    }
}

#[test]
fn rejects_null_coercions_and_nested_values_for_all_fields() {
    for field in FIELDS {
        for value in [Value::Null, json!(true), json!([]), json!({})] {
            let bytes = changed(field, value);
            assert_eq!(Catalog::parse(&bytes), Err(Error::InvalidJson), "{field}");
        }
        let wrong_scalar = if field == "schema" {
            json!("1")
        } else {
            json!(1)
        };
        assert_eq!(
            Catalog::parse(&changed(field, wrong_scalar)),
            Err(Error::InvalidJson)
        );
    }
}

#[test]
fn schema_is_exact_unsigned_integer_one_and_future_is_rejected() {
    for schema in [0, 2, u64::MAX] {
        assert_eq!(
            Catalog::parse(&changed("schema", json!(schema))),
            Err(Error::UnsupportedSchema)
        );
    }
    let original = serde_json::to_string(&document()).unwrap();
    for schema in ["1.0", "1e0", "-1", "-0", "18446744073709551616"] {
        let bytes = original.replace("\"schema\":1", &format!("\"schema\":{schema}"));
        assert_eq!(
            Catalog::parse(bytes.as_bytes()),
            Err(Error::InvalidJson),
            "{schema}"
        );
    }
}

#[test]
fn repository_and_channel_are_exact_not_prefixes_or_alternate_origins() {
    for repository in [
        "gypg/harbordesk",
        "Gypg/HarborDesk",
        "gypg/HarborDesk/",
        "gypg/HarborDesk.evil",
        " gypg/HarborDesk",
        "gypg/HarborDesk\n",
        "gypg/HarborDesk\0",
        "gypg/HarborDеsk",
        "other/HarborDesk",
        "https://github.com/gypg/HarborDesk",
        "gypg%2fHarborDesk",
    ] {
        assert_eq!(
            Catalog::parse(&changed("repository", json!(repository))),
            Err(Error::WrongRepository)
        );
    }
    for channel in [
        "",
        "stable",
        "preview",
        "Candidate",
        "candidate ",
        "candidate\0",
    ] {
        assert_eq!(
            Catalog::parse(&changed("channel", json!(channel))),
            Err(Error::WrongChannel)
        );
    }
}

#[test]
fn catalog_requires_a_canonical_preview_version() {
    assert_eq!(
        Catalog::parse(&changed("version", json!("0.6.0"))),
        Err(Error::CandidateRequiresPreview)
    );
    for version in [
        "0.6",
        "v0.6.0-preview.24",
        "0.6.0-preview.024",
        "0.6.0-preview.24/../a.zip",
    ] {
        assert_eq!(
            Catalog::parse(&changed("version", json!(version))),
            Err(Error::InvalidVersion)
        );
    }
    let maximum = format!("{0}.{0}.{0}-preview.{0}", u64::MAX);
    assert_eq!(
        Catalog::parse(&changed("version", json!(maximum)))
            .unwrap()
            .version()
            .preview(),
        Some(u64::MAX)
    );
}

#[test]
fn hashes_and_commit_require_their_exact_lengths_and_ascii_hex() {
    for (field, length, error) in [
        ("artifact_commit", 40, Error::InvalidArtifactCommit),
        ("portable_sha256", 64, Error::InvalidPortableSha256),
        ("source_sha256", 64, Error::InvalidSourceSha256),
    ] {
        for text in [
            String::new(),
            "a".repeat(length - 1),
            "a".repeat(length + 1),
            "g".repeat(length),
            format!(" {}", "a".repeat(length - 1)),
            format!("{}\n", "a".repeat(length - 1)),
            format!("{}\0", "a".repeat(length - 1)),
            "ａ".repeat(length),
            "é".repeat(length / 2),
        ] {
            assert_eq!(
                Catalog::parse(&changed(field, json!(text))),
                Err(error),
                "{field}"
            );
        }
    }
    for commit in [
        "main",
        "v0.6.0-preview.24",
        "HEAD",
        "refs/heads/main",
        "../main",
    ] {
        assert_eq!(
            Catalog::parse(&changed("artifact_commit", json!(commit))),
            Err(Error::InvalidArtifactCommit)
        );
    }
}

#[test]
fn rejects_nonobject_roots_including_a_struct_shaped_array() {
    let doc = document();
    let values: Vec<_> = FIELDS.iter().map(|field| doc[field].clone()).collect();
    for value in [
        Value::Null,
        json!(true),
        json!(1),
        json!("catalog"),
        json!([]),
        json!(values),
    ] {
        assert_eq!(
            Catalog::parse(&serde_json::to_vec(&value).unwrap()),
            Err(Error::InvalidJson)
        );
    }
}

#[test]
fn malformed_encoding_trailing_documents_and_comments_are_errors() {
    for bytes in [
        b"".as_slice(),
        b"{".as_slice(),
        b"{}\0".as_slice(),
        b"// comment\n{}".as_slice(),
        b"\xff{}".as_slice(),
    ] {
        assert_eq!(Catalog::parse(bytes), Err(Error::InvalidJson));
    }
    let mut bom = b"\xef\xbb\xbf".to_vec();
    bom.extend_from_slice(FIXTURE);
    assert_eq!(Catalog::parse(&bom), Err(Error::InvalidJson));
    for suffix in [
        b"{}".as_slice(),
        b"[]".as_slice(),
        b"false".as_slice(),
        b"\0".as_slice(),
        b"// tail".as_slice(),
    ] {
        let mut bytes = FIXTURE.to_vec();
        bytes.extend_from_slice(suffix);
        assert_eq!(Catalog::parse(&bytes), Err(Error::InvalidJson));
    }
    let end_of_object = FIXTURE.iter().rposition(|byte| *byte == b'}').unwrap();
    for end in 0..=end_of_object {
        assert!(
            Catalog::parse(&FIXTURE[..end]).is_err(),
            "accepted truncation at {end}"
        );
    }
}

#[test]
fn exact_document_size_limit_includes_whitespace_and_input_is_unchanged() {
    let mut bytes = FIXTURE.to_vec();
    bytes.resize(MAX_CATALOG_BYTES, b' ');
    let before = bytes.clone();
    assert_eq!(Catalog::parse(&bytes), Catalog::parse(FIXTURE));
    assert_eq!(bytes, before);
    bytes.push(b' ');
    assert_eq!(Catalog::parse(&bytes), Err(Error::TooLarge));
}

#[test]
fn evaluation_distinguishes_adjacent_new_same_and_old_versions() {
    assert!(matches!(
        evaluate(FIXTURE, "0.6.0-preview.23").unwrap(),
        Assessment::Newer(_)
    ));
    assert_eq!(evaluate(FIXTURE, "0.6.0-preview.24"), Ok(Assessment::Same));
    assert_eq!(evaluate(FIXTURE, "0.6.0-preview.25"), Ok(Assessment::Older));
    let catalog = Catalog::parse(FIXTURE).unwrap();
    assert_eq!(
        catalog.assess(&Version::parse("0.6.0-preview.25").unwrap()),
        Assessment::Older
    );
}

#[test]
fn newer_offer_uses_only_fixed_commit_urls_and_expected_pair_hashes() {
    let Assessment::Newer(offer) = evaluate(FIXTURE, "0.6.0-preview.23").unwrap() else {
        panic!("expected newer offer");
    };
    assert_eq!(offer.version().to_string(), "0.6.0-preview.24");
    assert_eq!(offer.artifact_commit(), COMMIT);
    let base = format!("https://raw.githubusercontent.com/gypg/HarborDesk/{COMMIT}");
    assert_eq!(
        offer.portable().filename(),
        "HarborDock-0.6.0-preview.24-windows-x64-candidate.zip"
    );
    assert_eq!(
        offer.source().filename(),
        "HarborDock-0.6.0-preview.24-source-candidate.zip"
    );
    assert_eq!(
        offer.portable().url(),
        format!("{base}/{}", offer.portable().filename())
    );
    assert_eq!(
        offer.source().url(),
        format!("{base}/{}", offer.source().filename())
    );
    assert_eq!(offer.checksums_url(), format!("{base}/SHA256SUMS.txt"));
    assert_eq!(offer.portable().sha256(), PORTABLE);
    assert_eq!(offer.source().sha256(), SOURCE);
}

#[test]
fn same_version_does_not_offer_a_timestamp_or_hash_based_replacement() {
    let mut doc = document();
    doc["artifact_commit"] = json!("f".repeat(40));
    doc["portable_sha256"] = json!("c".repeat(64));
    doc["source_sha256"] = json!("d".repeat(64));
    assert_eq!(
        evaluate(&serde_json::to_vec(&doc).unwrap(), "0.6.0-preview.24"),
        Ok(Assessment::Same)
    );
}

#[test]
fn older_and_same_base_stable_installations_never_get_offers() {
    for current in [
        "0.6.0-preview.25",
        "0.6.0-preview.18446744073709551615",
        "0.6.0",
        "0.6.1-preview.0",
        "1.0.0",
    ] {
        assert_eq!(
            evaluate(FIXTURE, current),
            Ok(Assessment::Older),
            "{current}"
        );
    }
    let high_sequence_old_base = changed("version", json!("0.5.99-preview.18446744073709551615"));
    assert_eq!(
        evaluate(&high_sequence_old_base, "0.6.0-preview.0"),
        Ok(Assessment::Older)
    );
    let next_base = changed("version", json!("0.6.1-preview.0"));
    assert!(matches!(
        evaluate(&next_base, "0.6.0").unwrap(),
        Assessment::Newer(_)
    ));
}

#[test]
fn malformed_current_version_never_produces_an_offer() {
    for current in [
        "",
        "bad",
        "v0.6.0-preview.23",
        "0.6.0-preview.023",
        "0.6.0-preview.18446744073709551616",
    ] {
        assert_eq!(evaluate(FIXTURE, current), Err(Error::InvalidVersion));
    }
}

#[test]
fn even_same_and_older_catalogs_must_pass_all_field_validation() {
    for (field, value) in [
        ("schema", json!(2)),
        ("repository", json!("other/repo")),
        ("channel", json!("stable")),
        ("artifact_commit", json!("main")),
        ("portable_sha256", json!("bad")),
        ("source_sha256", json!("bad")),
    ] {
        for current in ["0.6.0-preview.24", "0.6.0-preview.99"] {
            assert!(
                evaluate(&changed(field, value.clone()), current).is_err(),
                "{field}"
            );
        }
    }
}

#[test]
fn parser_errors_do_not_echo_unknown_values_or_document_contents() {
    let secret_text = "private-document-marker";
    let error = Catalog::parse(&changed("arbitrary", json!(secret_text))).unwrap_err();
    assert!(!error.to_string().contains(secret_text));
    assert!(!format!("{error:?}").contains(secret_text));
    assert_eq!(
        Error::WrongChannel.to_string(),
        "catalog channel must be candidate"
    );
}

#[test]
fn byte_mutations_cannot_create_offers_outside_the_fixed_repository_contract() {
    for index in 0..FIXTURE.len() {
        for replacement in [0, b'/', b'%', b'\n', 255] {
            let mut bytes = FIXTURE.to_vec();
            bytes[index] = replacement;
            if let Ok(Assessment::Newer(offer)) = evaluate(&bytes, "0.0.0-preview.0") {
                let root = format!(
                    "https://raw.githubusercontent.com/gypg/HarborDesk/{}/",
                    offer.artifact_commit()
                );
                assert_eq!(offer.artifact_commit().len(), 40);
                assert!(offer
                    .artifact_commit()
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit()));
                for download in [offer.portable(), offer.source()] {
                    assert_eq!(download.url(), format!("{root}{}", download.filename()));
                    assert_eq!(download.sha256().len(), 64);
                    assert!(!download.filename().contains(['/', '\\', '%', '#', '?']));
                }
                assert_eq!(offer.checksums_url(), format!("{root}SHA256SUMS.txt"));
            }
        }
    }
}
