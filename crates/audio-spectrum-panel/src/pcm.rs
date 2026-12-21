use crate::CaptureError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Encoding {
    Float32,
    Pcm16,
    Pcm24,
    Pcm32,
}
impl Encoding {
    pub fn bytes(self) -> usize {
        match self {
            Self::Pcm16 => 2,
            Self::Pcm24 => 3,
            _ => 4,
        }
    }
}

pub(crate) fn decode(
    bytes: &[u8],
    output: &mut [f32],
    encoding: Encoding,
) -> Result<(), CaptureError> {
    if bytes.len()
        != output
            .len()
            .checked_mul(encoding.bytes())
            .ok_or(CaptureError::InvalidPacket)?
    {
        return Err(CaptureError::InvalidPacket);
    }
    for (sample, raw) in output.iter_mut().zip(bytes.chunks_exact(encoding.bytes())) {
        *sample = match encoding {
            Encoding::Float32 => f32::from_le_bytes(raw.try_into().unwrap()),
            Encoding::Pcm16 => f32::from(i16::from_le_bytes(raw.try_into().unwrap())) / 32768.0,
            Encoding::Pcm24 => {
                let value = ((i32::from(raw[2]) << 24)
                    | (i32::from(raw[1]) << 16)
                    | (i32::from(raw[0]) << 8))
                    >> 8;
                value as f32 / 8_388_608.0
            }
            Encoding::Pcm32 => i32::from_le_bytes(raw.try_into().unwrap()) as f32 / 2_147_483_648.0,
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_pcm_extremes_and_silence_have_correct_little_endian_scaling() {
        for (encoding, bytes) in [
            (Encoding::Pcm16, vec![0, 128, 0, 0, 255, 127]),
            (Encoding::Pcm24, vec![0, 0, 128, 0, 0, 0, 255, 255, 127]),
            (
                Encoding::Pcm32,
                vec![0, 0, 0, 128, 0, 0, 0, 0, 255, 255, 255, 127],
            ),
        ] {
            let mut result = [0.0; 3];
            decode(&bytes, &mut result, encoding).unwrap();
            assert_eq!((result[0], result[1]), (-1.0, 0.0));
            assert!((result[2] - 1.0).abs() < 0.00004);
        }
    }
    #[test]
    fn float_input_preserves_non_finite_for_core_sanitization() {
        let bytes: Vec<_> = [f32::NAN, f32::INFINITY, -0.25]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let mut result = [0.0; 3];
        decode(&bytes, &mut result, Encoding::Float32).unwrap();
        assert!(result[0].is_nan() && result[1].is_infinite());
        assert_eq!(result[2], -0.25);
    }
    #[test]
    fn partial_or_mismatched_byte_packets_are_rejected_without_mutation() {
        let mut result = [0.5; 2];
        for encoding in [
            Encoding::Float32,
            Encoding::Pcm16,
            Encoding::Pcm24,
            Encoding::Pcm32,
        ] {
            assert_eq!(
                decode(&[0], &mut result, encoding),
                Err(CaptureError::InvalidPacket)
            );
            assert_eq!(result, [0.5; 2]);
        }
    }
}
