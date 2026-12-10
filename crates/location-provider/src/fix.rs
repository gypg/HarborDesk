use crate::error::Error;

/// A validated one-shot system location fix.
///
/// Coordinates are WGS-84 decimal degrees, latitude in `[-90, 90]`, longitude
/// in `[-180, 180]`. `accuracy_m` is the platform-reported horizontal accuracy
/// (1-sigma, metres), always finite and non-negative. Fields are public per the
/// integration contract; [`GeoFix::new`] is the validating constructor used by
/// the provider, and it rejects non-finite or out-of-range coordinates so
/// downstream weather requests cannot serialize nonsense.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeoFix {
    pub latitude: f64,
    pub longitude: f64,
    pub accuracy_m: f64,
}

impl GeoFix {
    /// Builds a fix after range validation.
    ///
    /// `accuracy_m` is sanitized: a missing/NaN/negative accuracy becomes
    /// `0.0` rather than failing the whole fix, because position is still
    /// usable without an accuracy estimate. Coordinates are never sanitized:
    /// an out-of-range latitude/longitude is a provider fault.
    pub fn new(latitude: f64, longitude: f64, accuracy_m: f64) -> Result<Self, Error> {
        if !latitude.is_finite() || !(-90.0..=90.0).contains(&latitude) {
            return Err(Error::Platform(format!(
                "latitude out of range: {latitude}"
            )));
        }
        if !longitude.is_finite() || !(-180.0..=180.0).contains(&longitude) {
            return Err(Error::Platform(format!(
                "longitude out of range: {longitude}"
            )));
        }
        let accuracy_m = if accuracy_m.is_finite() && accuracy_m >= 0.0 {
            accuracy_m
        } else {
            0.0
        };
        Ok(Self {
            latitude,
            longitude,
            accuracy_m,
        })
    }

    /// True when the fix is inside the WGS-84 domain and finite.
    pub fn is_plausible(&self) -> bool {
        self.latitude.is_finite()
            && self.longitude.is_finite()
            && self.accuracy_m.is_finite()
            && (-90.0..=90.0).contains(&self.latitude)
            && (-180.0..=180.0).contains(&self.longitude)
            && self.accuracy_m >= 0.0
    }

    /// Rounded decimal degrees suitable for a weather URL. Four decimals is
    /// ~11 m at the equator, below typical GPS/Wi-Fi accuracy; more precision
    /// would only over-share.
    pub fn rounded(&self) -> (f64, f64) {
        (
            (self.latitude * 10_000.0).round() / 10_000.0,
            (self.longitude * 10_000.0).round() / 10_000.0,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::GeoFix;
    use crate::error::Error;

    #[test]
    fn accepts_domain_corners_and_zero() {
        for (lat, lon) in [
            (0.0, 0.0),
            (90.0, 180.0),
            (-90.0, -180.0),
            (39.9042, 116.4074),
            (-33.8688, 151.2093),
        ] {
            let fix = GeoFix::new(lat, lon, 12.5).expect("corner accepted");
            assert_eq!(fix.latitude, lat);
            assert_eq!(fix.longitude, lon);
            assert_eq!(fix.accuracy_m, 12.5);
            assert!(fix.is_plausible());
        }
    }

    #[test]
    fn rejects_non_finite_and_out_of_range_coordinates() {
        for (lat, lon) in [
            (f64::NAN, 0.0),
            (0.0, f64::NAN),
            (f64::INFINITY, 0.0),
            (0.0, f64::NEG_INFINITY),
            (90.0001, 0.0),
            (-90.0001, 0.0),
            (0.0, 180.0001),
            (0.0, -180.0001),
        ] {
            assert!(
                matches!(GeoFix::new(lat, lon, 5.0), Err(Error::Platform(_))),
                "({lat}, {lon}) should be rejected"
            );
        }
    }

    #[test]
    fn negative_or_non_finite_accuracy_is_zeroed_not_fatal() {
        for acc in [f64::NAN, -1.0, f64::INFINITY, f64::NEG_INFINITY] {
            let fix = GeoFix::new(1.0, 2.0, acc).expect("position still valid");
            assert_eq!(fix.accuracy_m, 0.0);
        }
    }

    #[test]
    fn rounding_is_four_decimals_and_stable_at_boundaries() {
        let fix = GeoFix::new(39.90424999, -116.40744999, 3.0).unwrap();
        assert_eq!(fix.rounded(), (39.9042, -116.4074));
        let fix = GeoFix::new(90.0, -180.0, 0.0).unwrap();
        assert_eq!(fix.rounded(), (90.0, -180.0));
    }
}
