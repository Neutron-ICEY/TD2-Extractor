//! Optional runtime-only inputs. Never included in summaries or persisted entries.
use aes::{
    Aes192,
    cipher::{KeyIvInit, StreamCipher},
};
use ofb::Ofb;
use std::sync::Arc;
use zeroize::Zeroize;

pub(super) const PREFIX: usize = 256;

#[derive(Default)]
struct Material {
    key: [u8; 24],
    iv: [u8; 16],
}

impl Drop for Material {
    fn drop(&mut self) {
        self.key.zeroize();
        self.iv.zeroize();
    }
}

/// Runtime-only AES-192-OFB inputs for the community v37 format.
/// Clones share the same allocation. The last owner clears both arrays.
/// The caller remains responsible for clearing its own input buffers.
#[derive(Clone)]
pub struct V37Parameters(Arc<Material>);

impl V37Parameters {
    pub fn new(key: &[u8; 24], iv: &[u8; 16]) -> Self {
        let mut inner = Arc::new(Material::default());
        let material = Arc::get_mut(&mut inner).expect("new allocation has one owner");
        material.key.copy_from_slice(key);
        material.iv.copy_from_slice(iv);
        Self(inner)
    }

    // Each compressed page and the TOC have a separate starting position.
    // Nothing is carried between calls or exposed as a reusable byte stream.
    pub(super) fn transform(&self, data: &mut [u8]) {
        let size = data.len().min(PREFIX);
        let mut mode = Ofb::<Aes192>::new((&self.0.key).into(), (&self.0.iv).into());
        mode.apply_keystream(&mut data[..size]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes<const N: usize>(hex: &str) -> [u8; N] {
        assert_eq!(hex.len(), N * 2);
        std::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
    }

    #[test]
    fn nist_sp_800_38a_f_4_3_and_f_4_4() {
        // Public OFB-AES192 examples, NIST SP 800-38A, pp. 53–54.
        let parameters = V37Parameters::new(
            &bytes("8e73b0f7da0e6452c810f32b809079e562f8ead2522c6b7b"),
            &bytes("000102030405060708090a0b0c0d0e0f"),
        );
        let plaintext: [u8; 64] = bytes(concat!(
            "6bc1bee22e409f96e93d7e117393172a",
            "ae2d8a571e03ac9c9eb76fac45af8e51",
            "30c81c46a35ce411e5fbc1191a0a52ef",
            "f69f2445df4f9b17ad2b417be66c3710",
        ));
        let ciphertext: [u8; 64] = bytes(concat!(
            "cdc80d6fddf18cab34c25909c99a4174",
            "fcc28b8d4c63837c09e81700c1100401",
            "8d9a9aeac0f6596f559c6d4daf59a5f2",
            "6d9f200857ca6c3e9cac524bd9acc92a",
        ));
        for len in 0..=plaintext.len() {
            let mut sample = plaintext[..len].to_vec();
            parameters.transform(&mut sample);
            assert_eq!(sample, ciphertext[..len]);
            parameters.transform(&mut sample);
            assert_eq!(sample, plaintext[..len]);
        }
    }

    #[test]
    fn bounds_the_prefix_and_resets_for_every_buffer() {
        let key = [23; 24];
        let iv = [45; 16];
        let p = V37Parameters::new(&key, &iv);
        let clone = p.clone();
        assert!(Arc::ptr_eq(&p.0, &clone.0));
        drop(p);
        let source: Vec<u8> = (0..65536).map(|i| (i % 223) as u8).collect();
        let mut expected = source.clone();
        let mut mode = Ofb::<Aes192>::new((&key).into(), (&iv).into());
        mode.apply_keystream(&mut expected[..256]);
        for len in (0..=513).chain([4096, 65535, 65536]) {
            let mut buf = source[..len].to_vec();
            clone.transform(&mut buf);
            assert_eq!(buf.as_slice(), &expected[..len], "length {len}");
            clone.transform(&mut buf);
            assert_eq!(buf.as_slice(), &source[..len]);
        }
    }

    #[test]
    fn cipher_and_feedback_are_cleared_on_drop() {
        fn clears<T: zeroize::ZeroizeOnDrop>() {}
        clears::<Aes192>();
        clears::<ofb::OfbCore<Aes192>>();
        clears::<Ofb<Aes192>>();
    }
}
