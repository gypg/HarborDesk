//! Strict, offline HarborDock candidate catalog v1 policy.
//!
//! Parse all metadata before comparing versions. Only a strictly newer version
//! produces an offer, whose URLs use a fixed repository and full commit hash.
//!
//! ```
//! use harbor_update_catalog::{evaluate, Assessment};
//!
//! let json = br#"{
//!   "schema": 1,
//!   "repository": "gypg/HarborDesk",
//!   "channel": "candidate",
//!   "version": "0.6.0-preview.24",
//!   "artifact_commit": "0123456789abcdef0123456789abcdef01234567",
//!   "portable_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
//!   "source_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
//! }"#;
//! match evaluate(json, "0.6.0-preview.23")? {
//!     Assessment::Newer(offer) => {
//!         assert!(offer.portable().url().starts_with(
//!             "https://raw.githubusercontent.com/gypg/HarborDesk/"
//!         ));
//!         assert_eq!(offer.version().to_string(), "0.6.0-preview.24");
//!     }
//!     _ => panic!("expected newer candidate"),
//! }
//! # Ok::<(), harbor_update_catalog::Error>(())
//! ```

#![forbid(unsafe_code)]

mod version;

pub use version::{Version, MAX_VERSION_BYTES};

use serde::Deserialize;
use std::{cmp::Ordering, fmt};

pub const SCHEMA_VERSION: u64 = 1;
pub const REPOSITORY: &str = "gypg/HarborDesk";
pub const CHANNEL: &str = "candidate";
pub const MAX_CATALOG_BYTES: usize = 4096;
const RAW_ROOT: &str = "https://raw.githubusercontent.com/gypg/HarborDesk";

/// Stable errors contain no document contents, arbitrary URLs or local paths.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    TooLarge,
    InvalidJson,
    UnsupportedSchema,
    WrongRepository,
    WrongChannel,
    InvalidVersion,
    CandidateRequiresPreview,
    InvalidArtifactCommit,
    InvalidPortableSha256,
    InvalidSourceSha256,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::TooLarge => "catalog exceeds 4096 bytes",
            Self::InvalidJson => {
                "catalog must be one strict JSON object with exactly seven required fields"
            }
            Self::UnsupportedSchema => "catalog schema must be integer 1",
            Self::WrongRepository => "catalog repository must be gypg/HarborDesk",
            Self::WrongChannel => "catalog channel must be candidate",
            Self::InvalidVersion => {
                "version must be canonical M.m.p or M.m.p-preview.N with u64 segments"
            }
            Self::CandidateRequiresPreview => "candidate catalog version must contain -preview.N",
            Self::InvalidArtifactCommit => {
                "artifact_commit must contain exactly 40 ASCII hex characters"
            }
            Self::InvalidPortableSha256 => {
                "portable_sha256 must contain exactly 64 ASCII hex characters"
            }
            Self::InvalidSourceSha256 => {
                "source_sha256 must contain exactly 64 ASCII hex characters"
            }
        })
    }
}

impl std::error::Error for Error {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireCatalog {
    schema: u64,
    repository: String,
    channel: String,
    version: String,
    artifact_commit: String,
    portable_sha256: String,
    source_sha256: String,
}

/// Fully validated catalog. Construction is only available through `parse`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Catalog {
    version: Version,
    artifact_commit: String,
    portable_sha256: String,
    source_sha256: String,
}

impl Catalog {
    pub fn parse(json: &[u8]) -> Result<Self, Error> {
        if json.len() > MAX_CATALOG_BYTES {
            return Err(Error::TooLarge);
        }
        // Deserializing a Rust struct can also accept an ordered JSON array.
        // Require an object here without passing through Value (which would
        // erase duplicate keys before the derive could reject them).
        if json
            .iter()
            .copied()
            .find(|byte| !byte.is_ascii_whitespace())
            != Some(b'{')
        {
            return Err(Error::InvalidJson);
        }
        let wire: WireCatalog = serde_json::from_slice(json).map_err(|_| Error::InvalidJson)?;
        if wire.schema != SCHEMA_VERSION {
            return Err(Error::UnsupportedSchema);
        }
        if wire.repository != REPOSITORY {
            return Err(Error::WrongRepository);
        }
        if wire.channel != CHANNEL {
            return Err(Error::WrongChannel);
        }
        let version = Version::parse(&wire.version)?;
        if version.preview().is_none() {
            return Err(Error::CandidateRequiresPreview);
        }
        Ok(Self {
            version,
            artifact_commit: hex(wire.artifact_commit, 40, Error::InvalidArtifactCommit)?,
            portable_sha256: hex(wire.portable_sha256, 64, Error::InvalidPortableSha256)?,
            source_sha256: hex(wire.source_sha256, 64, Error::InvalidSourceSha256)?,
        })
    }

    pub fn version(&self) -> &Version {
        &self.version
    }

    pub fn artifact_commit(&self) -> &str {
        &self.artifact_commit
    }

    pub fn portable_sha256(&self) -> &str {
        &self.portable_sha256
    }

    pub fn source_sha256(&self) -> &str {
        &self.source_sha256
    }

    /// Compare the catalog to the running version. Equal/older versions never
    /// produce download metadata, even when their hashes or commit changed.
    pub fn assess(&self, current: &Version) -> Assessment {
        match self.version.cmp(current) {
            Ordering::Equal => Assessment::Same,
            Ordering::Less => Assessment::Older,
            Ordering::Greater => {
                let base = format!("{RAW_ROOT}/{}", self.artifact_commit);
                let portable = format!("HarborDock-{}-windows-x64-candidate.zip", self.version);
                let source = format!("HarborDock-{}-source-candidate.zip", self.version);
                Assessment::Newer(Offer {
                    version: self.version,
                    artifact_commit: self.artifact_commit.clone(),
                    portable: Download {
                        url: format!("{base}/{portable}"),
                        filename: portable,
                        sha256: self.portable_sha256.clone(),
                    },
                    source: Download {
                        url: format!("{base}/{source}"),
                        filename: source,
                        sha256: self.source_sha256.clone(),
                    },
                    checksums_url: format!("{base}/SHA256SUMS.txt"),
                })
            }
        }
    }
}

fn hex(text: String, length: usize, error: Error) -> Result<String, Error> {
    if text.len() != length || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(error);
    }
    Ok(text.to_ascii_lowercase())
}

/// Assessment is always relative to the caller's current version.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Assessment {
    Newer(Offer),
    Same,
    Older,
}

/// Fixed-origin, commit-pinned metadata for a strictly newer candidate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Offer {
    version: Version,
    artifact_commit: String,
    portable: Download,
    source: Download,
    checksums_url: String,
}

impl Offer {
    pub fn version(&self) -> &Version {
        &self.version
    }

    pub fn artifact_commit(&self) -> &str {
        &self.artifact_commit
    }

    pub fn portable(&self) -> &Download {
        &self.portable
    }

    pub fn source(&self) -> &Download {
        &self.source
    }

    pub fn checksums_url(&self) -> &str {
        &self.checksums_url
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Download {
    filename: String,
    url: String,
    sha256: String,
}

impl Download {
    pub fn filename(&self) -> &str {
        &self.filename
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Expected digest from the catalog, not a claim about downloaded bytes.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}

/// Pure convenience entry point. Invalid metadata/current versions return an
/// error; no result is silently converted to "same" or "newer".
pub fn evaluate(json: &[u8], current_version: &str) -> Result<Assessment, Error> {
    let catalog = Catalog::parse(json)?;
    let current = Version::parse(current_version)?;
    Ok(catalog.assess(&current))
}
