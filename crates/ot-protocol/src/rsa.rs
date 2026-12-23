//! Raw (unpadded) 1024-bit RSA, as the login packets use it.

use num_bigint::BigUint;

pub const BLOCK_SIZE: usize = 128;

/// Modulus of the public key that stock Open Tibia servers ship with (`key.pem`).
pub const OTSERV_MODULUS_HEX: &str = "9B646903B45B07AC956568D87353BD7165139DD7940703B03E6DD079399661B4A837AA60561D7CCB9452FA0080594909882AB5BCA58A1A1B35F8B1059B72B1212611C6152AD3DBB3CFBEE7ADC142A75D3D75971509C321C5C24A5BD51FD460F01B4E15BEB0DE1930528A5D3F15C1E3CBF5C401D6777E10ACAAB33DBE8D5B7FF5";

pub const PUBLIC_EXPONENT: u32 = 65537;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RsaPublicKey {
    modulus: BigUint,
}

impl RsaPublicKey {
    pub fn from_hex(hex: &str) -> Option<Self> {
        let modulus = BigUint::parse_bytes(hex.trim().as_bytes(), 16)?;
        (modulus.bits() > 1016 && modulus.bits() <= 1024).then_some(Self { modulus })
    }

    pub fn otserv() -> Self {
        Self::from_hex(OTSERV_MODULUS_HEX).expect("built-in modulus is valid")
    }

    /// Encrypts one block. The first byte of `block` must be 0 so the value is below the modulus.
    pub fn encrypt(&self, block: &[u8; BLOCK_SIZE]) -> [u8; BLOCK_SIZE] {
        pow(block, &BigUint::from(PUBLIC_EXPONENT), &self.modulus)
    }
}

/// The private half, for servers and for tests that play the server.
#[derive(Clone, Debug)]
pub struct RsaPrivateKey {
    modulus: BigUint,
    exponent: BigUint,
}

impl RsaPrivateKey {
    pub fn from_hex(modulus: &str, private_exponent: &str) -> Option<Self> {
        Some(Self {
            modulus: BigUint::parse_bytes(modulus.trim().as_bytes(), 16)?,
            exponent: BigUint::parse_bytes(private_exponent.trim().as_bytes(), 16)?,
        })
    }

    pub fn decrypt(&self, block: &[u8; BLOCK_SIZE]) -> [u8; BLOCK_SIZE] {
        pow(block, &self.exponent, &self.modulus)
    }
}

fn pow(block: &[u8; BLOCK_SIZE], exponent: &BigUint, modulus: &BigUint) -> [u8; BLOCK_SIZE] {
    let bytes = BigUint::from_bytes_be(block).modpow(exponent, modulus).to_bytes_be();
    let mut out = [0u8; BLOCK_SIZE];
    out[BLOCK_SIZE - bytes.len()..].copy_from_slice(&bytes);
    out
}

/// A key pair that exists only for tests. It protects nothing.
pub mod test_key {
    pub const MODULUS_HEX: &str = "a9459c1383616122f3116cca33a525e084c84191fb81d0934354a7c6f4e976bfda0ffec6c773fa467c80c190894ba7e896b3c36648d69e79c1e41376c3cdbc6d5eb79b3ff93f90660c9d25f1c77490d65f1f2bb50cafc0b56d4aad2aac0038669df73772a89b1f11e3800ab18adeb777d6b975016d551e4c48293674e930292b";
    pub const PRIVATE_EXPONENT_HEX: &str = "4edb59e99144155f95c3215e558ef345543682ad8270a87d625996cbce1ed12e716510390484182d2c254387951e84bb8b3175af39f199e4791a4aa30276def786a2e7978986bc4c58800511e842f5d0708ac91139d4667d54b176db5778d90e2b607c981617fa92bfced54552f8cd76710ef1218bbab3751369d91d37b28479";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_with_test_key() {
        let public = RsaPublicKey::from_hex(test_key::MODULUS_HEX).unwrap();
        let private = RsaPrivateKey::from_hex(test_key::MODULUS_HEX, test_key::PRIVATE_EXPONENT_HEX).unwrap();
        let mut block = [0u8; BLOCK_SIZE];
        for (i, b) in block.iter_mut().enumerate().skip(1) {
            *b = i as u8;
        }
        let sealed = public.encrypt(&block);
        assert_ne!(sealed, block);
        assert_eq!(private.decrypt(&sealed), block);
    }

    #[test]
    fn rejects_bad_modulus() {
        assert!(RsaPublicKey::from_hex("1234").is_none());
        assert!(RsaPublicKey::from_hex("not hex").is_none());
        assert_eq!(RsaPublicKey::otserv().modulus.bits(), 1024);
    }
}
