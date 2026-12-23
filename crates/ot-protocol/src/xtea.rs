//! XTEA (32 rounds) in the layout Tibia uses: 8-byte blocks of two little-endian u32.

pub type XteaKey = [u32; 4];

const DELTA: u32 = 0x9E37_79B9;
const ROUNDS: u32 = 32;

/// Encrypts in place. `data.len()` must be a multiple of 8.
pub fn encrypt(data: &mut [u8], key: &XteaKey) {
    debug_assert_eq!(data.len() % 8, 0);
    for block in data.as_chunks_mut::<8>().0 {
        let mut v0 = u32::from_le_bytes(block[0..4].try_into().unwrap());
        let mut v1 = u32::from_le_bytes(block[4..8].try_into().unwrap());
        let mut sum = 0u32;
        for _ in 0..ROUNDS {
            v0 =
                v0.wrapping_add((((v1 << 4) ^ (v1 >> 5)).wrapping_add(v1)) ^ sum.wrapping_add(key[(sum & 3) as usize]));
            sum = sum.wrapping_add(DELTA);
            v1 = v1.wrapping_add(
                (((v0 << 4) ^ (v0 >> 5)).wrapping_add(v0)) ^ sum.wrapping_add(key[((sum >> 11) & 3) as usize]),
            );
        }
        block[0..4].copy_from_slice(&v0.to_le_bytes());
        block[4..8].copy_from_slice(&v1.to_le_bytes());
    }
}

/// Decrypts in place. `data.len()` must be a multiple of 8.
pub fn decrypt(data: &mut [u8], key: &XteaKey) {
    debug_assert_eq!(data.len() % 8, 0);
    for block in data.as_chunks_mut::<8>().0 {
        let mut v0 = u32::from_le_bytes(block[0..4].try_into().unwrap());
        let mut v1 = u32::from_le_bytes(block[4..8].try_into().unwrap());
        let mut sum = DELTA.wrapping_mul(ROUNDS);
        for _ in 0..ROUNDS {
            v1 = v1.wrapping_sub(
                (((v0 << 4) ^ (v0 >> 5)).wrapping_add(v0)) ^ sum.wrapping_add(key[((sum >> 11) & 3) as usize]),
            );
            sum = sum.wrapping_sub(DELTA);
            v0 =
                v0.wrapping_sub((((v1 << 4) ^ (v1 >> 5)).wrapping_add(v1)) ^ sum.wrapping_add(key[(sum & 3) as usize]));
        }
        block[0..4].copy_from_slice(&v0.to_le_bytes());
        block[4..8].copy_from_slice(&v1.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let key = [0x0123_4567, 0x89AB_CDEF, 0xDEAD_BEEF, 0x0BAD_F00D];
        let plain: Vec<u8> = (0u8..64).collect();
        let mut data = plain.clone();
        encrypt(&mut data, &key);
        assert_ne!(data, plain);
        decrypt(&mut data, &key);
        assert_eq!(data, plain);
    }

    /// Reference vector computed with the server test client (tfs860-build/bot.py `enc`).
    #[test]
    fn matches_reference_vector() {
        let key = [1, 2, 3, 4];
        let mut data = *b"\x05\x00hello\x33";
        encrypt(&mut data, &key);
        assert_eq!(data, REFERENCE);
    }

    const REFERENCE: [u8; 8] = [0x17, 0xfe, 0xe9, 0x88, 0xa0, 0x02, 0x64, 0x93];
}
