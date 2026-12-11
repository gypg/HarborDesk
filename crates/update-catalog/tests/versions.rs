use harbor_update_catalog::{Error, Version, MAX_VERSION_BYTES};
use std::cmp::Ordering;

#[test]
fn strict_versions_round_trip_and_preserve_all_unsigned_segments() {
    for text in [
        "0.0.0",
        "0.0.0-preview.0",
        "0.6.0-preview.24",
        "1.4294967296.0-preview.4294967296",
        "18446744073709551615.18446744073709551615.18446744073709551615-preview.18446744073709551615",
    ] {
        let version: Version = text.parse().unwrap();
        assert_eq!(version.to_string(), text);
        assert_eq!(Version::parse(&version.to_string()).unwrap(), version);
    }
    let maximum = format!("{0}.{0}.{0}-preview.{0}", u64::MAX);
    assert_eq!(maximum.len(), MAX_VERSION_BYTES);
    let maximum = Version::parse(&maximum).unwrap();
    assert_eq!(maximum.major(), u64::MAX);
    assert_eq!(maximum.minor(), u64::MAX);
    assert_eq!(maximum.patch(), u64::MAX);
    assert_eq!(maximum.preview(), Some(u64::MAX));
}

#[test]
fn integer_overflow_in_every_position_is_an_error() {
    for text in [
        "18446744073709551616.0.0-preview.1",
        "0.18446744073709551616.0-preview.1",
        "0.0.18446744073709551616-preview.1",
        "0.0.0-preview.18446744073709551616",
        "184467440737095516160.0.0",
    ] {
        assert_eq!(Version::parse(text), Err(Error::InvalidVersion), "{text}");
    }
}

#[test]
fn rejects_noncanonical_versions_instead_of_coercing_to_zero() {
    for text in [
        "",
        "0",
        "0.6",
        "0.6.0.0",
        "0.6.",
        ".6.0",
        "0..0",
        "v0.6.0-preview.24",
        "V0.6.0-preview.24",
        "HarborDesk Dock 0.6.0-preview.24",
        " 0.6.0-preview.24",
        "0.6.0-preview.24 ",
        "0.6.0-preview.24\n",
        "+0.6.0-preview.24",
        "-0.6.0-preview.24",
        "0.-6.0-preview.24",
        "0.6.+0-preview.24",
        "0.6.0-preview.-24",
        "0.6.0-preview.+24",
        "00.6.0-preview.24",
        "0.06.0-preview.24",
        "0.6.00-preview.24",
        "0.6.0-preview.024",
        "0.6.0-preview.",
        "0.6.0-preview.24.1",
        "0.6.0-preview.24-preview.1",
        "0.6.0-preview",
        "0.6.0-PREVIEW.24",
        "0.6.0-alpha.24",
        "0.6.0-rc.24",
        "0.6.0-preview.2e1",
        "0.6.0-preview.0x10",
        "0.6.0-preview.24+build.1",
        "0.6.0+build.1",
        "０.6.0-preview.24",
        "0.6.0-preview.٢٤",
        "0.6.0-preview.24\0",
        "0.6.0-preview.24/../other",
        "0.6.0-preview.24?url=https://example.invalid/",
        "0.6.0-preview.24#fragment",
        "0.6.0-preview.24%2f..",
        "0.6.0-preview.24\\file",
    ] {
        assert_eq!(Version::parse(text), Err(Error::InvalidVersion), "{text:?}");
    }
    assert_eq!(
        Version::parse(&"9".repeat(MAX_VERSION_BYTES + 1)),
        Err(Error::InvalidVersion)
    );
}

#[test]
fn adjacent_and_large_version_segments_compare_numerically() {
    for (newer, older) in [
        ("0.6.0-preview.10", "0.6.0-preview.9"),
        ("0.6.0-preview.24", "0.6.0-preview.23"),
        ("0.6.0-preview.100", "0.6.0-preview.99"),
        ("0.10.0-preview.0", "0.9.99-preview.999"),
        ("1.0.0-preview.0", "0.99.99-preview.999"),
        ("0.6.1-preview.0", "0.6.0-preview.18446744073709551615"),
        ("0.6.0-preview.4294967296", "0.6.0-preview.4294967295"),
        (
            "0.6.0-preview.18446744073709551615",
            "0.6.0-preview.9223372036854775807",
        ),
    ] {
        let newer = Version::parse(newer).unwrap();
        let older = Version::parse(older).unwrap();
        assert!(newer > older, "{newer} must be greater than {older}");
        assert!(older < newer);
        assert_eq!(newer.partial_cmp(&older), Some(Ordering::Greater));
    }
}

#[test]
fn stable_base_ranks_above_its_previews_and_below_the_next_base() {
    let stable = Version::parse("0.6.0").unwrap();
    assert_eq!(stable.preview(), None);
    for preview in [0, 1, 24, u64::MAX] {
        assert!(stable > Version::parse(&format!("0.6.0-preview.{preview}")).unwrap());
    }
    assert!(stable < Version::parse("0.6.1-preview.0").unwrap());
    assert!(stable < Version::parse("0.7.0-preview.0").unwrap());
}

#[test]
fn complete_order_is_antisymmetric_and_transitive_across_rollovers() {
    let ordered = [
        "0.0.0-preview.0",
        "0.0.0-preview.9",
        "0.0.0-preview.10",
        "0.0.0",
        "0.0.1-preview.0",
        "0.0.1",
        "0.6.0-preview.24",
        "0.6.0-preview.18446744073709551615",
        "0.6.0",
        "0.9.99",
        "0.10.0-preview.0",
        "1.0.0-preview.0",
        "1.0.0",
        "18446744073709551615.0.0-preview.0",
    ]
    .map(|text| Version::parse(text).unwrap());
    for (left_index, left) in ordered.iter().enumerate() {
        for (right_index, right) in ordered.iter().enumerate() {
            assert_eq!(left.cmp(right), left_index.cmp(&right_index));
            assert_eq!(left.cmp(right), right.cmp(left).reverse());
            assert_eq!(left == right, left.cmp(right) == Ordering::Equal);
        }
    }
    for left in ordered {
        for middle in ordered {
            for right in ordered {
                if left < middle && middle < right {
                    assert!(left < right);
                }
            }
        }
    }
}
