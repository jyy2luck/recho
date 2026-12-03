use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use std::{
    borrow::Cow,
    io::{self, Write},
};

const RAW: i64 = 0;
const ZLIB: i64 = 1;
const MIN_COMPRESS_BYTES: usize = 4 * 1024;

pub(super) fn pack(bytes: &[u8]) -> (i64, Cow<'_, [u8]>) {
    if bytes.len() >= MIN_COMPRESS_BYTES {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        if let Ok(compressed) = encoder.write_all(bytes).and_then(|()| encoder.finish())
            && compressed.len() <= bytes.len() - bytes.len().div_ceil(10)
        {
            return (ZLIB, Cow::Owned(compressed));
        }
    }
    (RAW, Cow::Borrowed(bytes))
}

pub(super) fn unpack(
    codec: i64,
    bytes: Vec<u8>,
    expected_len: usize,
    max_len: usize,
) -> io::Result<Vec<u8>> {
    if expected_len > max_len {
        return Err(invalid_data("Captured payload exceeds the storage limit"));
    }
    match codec {
        RAW if bytes.len() == expected_len => Ok(bytes),
        RAW => Err(invalid_data("Captured payload length does not match")),
        ZLIB => {
            // Leave room to detect excess output and let the decoder verify the trailer.
            let capacity = expected_len
                .checked_add(1)
                .ok_or_else(|| invalid_data("Captured payload length is invalid"))?;
            let mut decoded = Vec::new();
            decoded
                .try_reserve_exact(capacity)
                .map_err(io::Error::other)?;
            let mut decoder = Decompress::new(true);
            let status = decoder
                .decompress_vec(&bytes, &mut decoded, FlushDecompress::Finish)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            if status != Status::StreamEnd
                || decoded.len() != expected_len
                || decoder.total_in() != bytes.len() as u64
            {
                return Err(invalid_data(
                    "Captured compressed payload is incomplete or invalid",
                ));
            }
            Ok(decoded)
        }
        _ => Err(invalid_data("Unknown captured payload codec")),
    }
}

fn invalid_data(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_codec_preserves_raw_and_compressed_bytes() {
        let small = vec![0xff; MIN_COMPRESS_BYTES - 1];
        let (codec, stored) = pack(&small);
        assert_eq!(codec, RAW);
        assert!(matches!(stored, Cow::Borrowed(_)));
        assert_eq!(
            unpack(codec, stored.into_owned(), small.len(), small.len()).unwrap(),
            small
        );

        let large = vec![0xff; MIN_COMPRESS_BYTES];
        let (codec, stored) = pack(&large);
        assert_eq!(codec, ZLIB);
        assert!(stored.len() <= large.len() * 9 / 10);
        assert_eq!(
            unpack(codec, stored.into_owned(), large.len(), large.len()).unwrap(),
            large
        );

        let mut state = 7u32;
        let random = (0..MIN_COMPRESS_BYTES)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
            .collect::<Vec<_>>();
        assert_eq!(pack(&random), (RAW, Cow::Borrowed(random.as_slice())));
    }

    #[test]
    fn capture_codec_validates_length_and_compressed_stream() {
        let original = vec![0xff; MIN_COMPRESS_BYTES];
        let (_, stored) = pack(&original);
        let mut invalid = stored.clone().into_owned();
        invalid.pop();
        assert!(unpack(ZLIB, invalid, original.len(), original.len()).is_err());

        let mut invalid = stored.clone().into_owned();
        invalid.push(0);
        assert!(unpack(ZLIB, invalid, original.len(), original.len()).is_err());
        assert!(
            unpack(
                ZLIB,
                stored.clone().into_owned(),
                original.len() - 1,
                original.len()
            )
            .is_err()
        );
        assert!(
            unpack(
                ZLIB,
                stored.into_owned(),
                original.len(),
                original.len() - 1
            )
            .is_err()
        );
        assert!(unpack(RAW, vec![1], 0, 1).is_err());
        assert!(unpack(2, vec![], 0, 1).is_err());
    }
}
