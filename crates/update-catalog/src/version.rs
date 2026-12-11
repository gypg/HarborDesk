use crate::Error;
use std::{cmp::Ordering, fmt, str::FromStr};

/// Maximum spelling of four u64 segments and the `-preview.` separator.
pub const MAX_VERSION_BYTES: usize = 91;

/// Canonical `M.m.p` or `M.m.p-preview.N`, with numeric ordering.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Version {
    core: [u64; 3],
    preview: Option<u64>,
}

impl Version {
    pub fn parse(text: &str) -> Result<Self, Error> {
        if text.is_empty() || text.len() > MAX_VERSION_BYTES {
            return Err(Error::InvalidVersion);
        }
        let (core, preview) = match text.split_once("-preview.") {
            Some((core, preview)) => (core, Some(integer(preview)?)),
            None => (text, None),
        };
        let mut parts = core.split('.');
        let core = [
            integer(parts.next().ok_or(Error::InvalidVersion)?)?,
            integer(parts.next().ok_or(Error::InvalidVersion)?)?,
            integer(parts.next().ok_or(Error::InvalidVersion)?)?,
        ];
        if parts.next().is_some() {
            return Err(Error::InvalidVersion);
        }
        Ok(Self { core, preview })
    }

    pub fn major(&self) -> u64 {
        self.core[0]
    }

    pub fn minor(&self) -> u64 {
        self.core[1]
    }

    pub fn patch(&self) -> u64 {
        self.core[2]
    }

    pub fn preview(&self) -> Option<u64> {
        self.preview
    }
}

fn integer(text: &str) -> Result<u64, Error> {
    if text.is_empty()
        || !text.bytes().all(|byte| byte.is_ascii_digit())
        || (text.len() > 1 && text.starts_with('0'))
    {
        return Err(Error::InvalidVersion);
    }
    text.parse().map_err(|_| Error::InvalidVersion)
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| match (self.preview, other.preview) {
                (Some(left), Some(right)) => left.cmp(&right),
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}.{}.{}",
            self.major(),
            self.minor(),
            self.patch()
        )?;
        if let Some(preview) = self.preview {
            write!(formatter, "-preview.{preview}")?;
        }
        Ok(())
    }
}

impl FromStr for Version {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}
