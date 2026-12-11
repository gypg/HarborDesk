//! Pure streaming boundary policy shared by WinHTTP and offline tests.

use crate::TransportError;
use harbor_update_catalog::MAX_CATALOG_BYTES;

pub(crate) struct Body {
    bytes: Vec<u8>,
    expected: Option<usize>,
}

impl Body {
    pub(crate) fn new(status: u32, content_length: Option<&str>) -> Result<Self, TransportError> {
        if (300..400).contains(&status) {
            return Err(TransportError::Redirect);
        }
        if status != 200 {
            return Err(TransportError::Http(status));
        }
        let expected = content_length
            .map(|text| {
                let text = text.trim();
                if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(TransportError::InvalidResponse);
                }
                let length = text.parse::<u64>().map_err(|_| TransportError::TooLarge)?;
                if length > MAX_CATALOG_BYTES as u64 {
                    return Err(TransportError::TooLarge);
                }
                Ok(length as usize)
            })
            .transpose()?;
        Ok(Self {
            bytes: Vec::new(),
            expected,
        })
    }

    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<(), TransportError> {
        if bytes.len() > MAX_CATALOG_BYTES - self.bytes.len() {
            return Err(TransportError::TooLarge);
        }
        if self
            .expected
            .is_some_and(|n| self.bytes.len() + bytes.len() > n)
        {
            return Err(TransportError::InvalidResponse);
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<Vec<u8>, TransportError> {
        if self.expected.is_some_and(|n| n != self.bytes.len()) {
            return Err(TransportError::InvalidResponse);
        }
        Ok(self.bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_4096_with_or_without_length_and_rejects_next_byte() {
        for length in [None, Some("4096")] {
            let mut body = Body::new(200, length).unwrap();
            body.push(&[b' '; 2048]).unwrap();
            body.push(&[b' '; 2048]).unwrap();
            assert_eq!(body.push(b"x"), Err(TransportError::TooLarge));
            assert_eq!(body.finish().unwrap().len(), 4096);
        }
    }

    #[test]
    fn rejects_redirects_errors_and_bad_lengths_before_body() {
        for status in [301, 302, 303, 307, 308, 399] {
            assert!(matches!(
                Body::new(status, None),
                Err(TransportError::Redirect)
            ));
        }
        for status in [204, 206, 401, 404, 500] {
            assert!(matches!(Body::new(status, None), Err(TransportError::Http(n)) if n == status));
        }
        for length in ["", "+1", "-1", "1, 1", "1.0", "四"] {
            assert!(matches!(
                Body::new(200, Some(length)),
                Err(TransportError::InvalidResponse)
            ));
        }
        for length in ["4097", "18446744073709551616"] {
            assert!(matches!(
                Body::new(200, Some(length)),
                Err(TransportError::TooLarge)
            ));
        }
    }

    #[test]
    fn checks_truncation_and_overrun_and_accepts_empty_at_transport_layer() {
        let mut body = Body::new(200, Some("3")).unwrap();
        body.push(b"ab").unwrap();
        assert_eq!(body.finish(), Err(TransportError::InvalidResponse));
        let mut body = Body::new(200, Some("2")).unwrap();
        assert_eq!(body.push(b"abc"), Err(TransportError::InvalidResponse));
        assert!(Body::new(200, Some("0"))
            .unwrap()
            .finish()
            .unwrap()
            .is_empty());
    }
}
