// SPDX-License-Identifier: Apache-2.0

//! How the keyring's dialog hands a password to the Secret Service: the "sx-aes-1"
//! exchange both gnome-keyring and oo7 speak. Each side sends a public key
//! (Diffie-Hellman over RFC 3526's 1536-bit group 5, generator 2); the shared number,
//! as 192 bytes, goes through HKDF-SHA256 (no salt, no info) to a 16 byte key; the
//! password is encrypted with AES-128-CBC and PKCS#7 padding under a fresh IV.
//!
//! On the bus it is text: the line `[sx-aes-1]`, then `name=base64` lines (`public`,
//! and with a password `secret` and `iv`).
//!
//! It keeps the password out of a bus monitor's plain sight. It does not prove who the
//! other side is: that is the caller check in the parent module.

use aes::cipher::{BlockEncryptMut, KeyIvInit, generic_array::GenericArray};
use base64::prelude::{BASE64_STANDARD, Engine as _};
use crypto_bigint::{
    Odd, U1536,
    modular::{FixedMontyForm, FixedMontyParams},
};
use ring::rand::{SecureRandom, SystemRandom};

const HEADER: &str = "[sx-aes-1]";
/// The longest exchange text read (a public key is 256 base64 characters).
pub const MAX_TEXT: usize = 4096;
/// The group's size in bytes.
const SIZE: usize = 192;
const BLOCK: usize = 16;

/// RFC 3526, section 2 (group 5): 2^1536 - 2^1472 - 1 + 2^64 * ([2^1406 pi] + 741804).
const PRIME: &str = concat!(
    "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74",
    "020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F1437",
    "4FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED",
    "EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF05",
    "98DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB",
    "9ED529077096966D670C354E4ABC9804F1746C08CA237327FFFFFFFFFFFFFFFF",
);

/// Bytes overwritten when dropped.
struct Wiped<const N: usize>([u8; N]);

impl<const N: usize> Drop for Wiped<N> {
    fn drop(&mut self) {
        self.0.fill(0);
        std::hint::black_box(&mut self.0);
    }
}

/// One dialog's side of the exchange. No Debug output.
pub struct Exchange {
    private: Wiped<SIZE>,
    public: Vec<u8>,
}

/// The key both sides share, once the other side's public key is known.
pub struct Shared(Wiped<BLOCK>);

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0u8; N];
    SystemRandom::new().fill(&mut bytes).ok()?;
    Some(bytes)
}

/// `base` to the power `exponent` in the group, as 192 bytes.
fn power(base: &U1536, exponent: &[u8; SIZE]) -> [u8; SIZE] {
    let params = FixedMontyParams::new(Odd::<U1536>::from_be_hex(PRIME));
    let result = FixedMontyForm::new(base, &params)
        .pow(&U1536::from_be_slice(exponent))
        .retrieve();
    let mut out = [0u8; SIZE];
    out.copy_from_slice(result.to_be_bytes().as_ref());
    out
}

impl Exchange {
    /// A fresh key pair; None when the kernel gives no random bytes.
    pub fn new() -> Option<Self> {
        Some(Self::with_private(random()?))
    }

    fn with_private(private: [u8; SIZE]) -> Self {
        let public = power(&U1536::from_u64(2), &private).to_vec();
        Self {
            private: Wiped(private),
            public,
        }
    }

    /// What starts the exchange: the public key alone.
    pub fn begin(&self) -> String {
        format!(
            "{HEADER}\npublic={}\n",
            BASE64_STANDARD.encode(&self.public)
        )
    }

    /// The key shared with the side that sent `text`; None when it is not a usable
    /// exchange (0, 1 and the group's ends would give a key anybody knows).
    pub fn receive(&self, text: &str) -> Option<Shared> {
        let public = field(text, "public")?;
        let skip = public.iter().take_while(|b| **b == 0).count();
        let public = &public[skip..];
        if public.len() > SIZE {
            return None;
        }
        let mut wide = [0u8; SIZE];
        wide[SIZE - public.len()..].copy_from_slice(public);
        let theirs = U1536::from_be_slice(&wide);
        let last = U1536::from_be_hex(PRIME).wrapping_sub(&U1536::ONE);
        if theirs <= U1536::ONE || theirs >= last {
            return None;
        }
        let secret = Wiped(power(&theirs, &self.private.0));
        let mut key = Wiped([0u8; BLOCK]);
        expand(&secret.0, &mut key.0)?;
        Some(Shared(key))
    }

    /// The answer with a password in it.
    pub fn send(&self, shared: &Shared, secret: &[u8]) -> Option<String> {
        let iv: [u8; BLOCK] = random()?;
        let sealed = encrypt(&shared.0.0, &iv, secret);
        Some(format!(
            "{}secret={}\niv={}\n",
            self.begin(),
            BASE64_STANDARD.encode(sealed),
            BASE64_STANDARD.encode(iv)
        ))
    }
}

/// HKDF-SHA256's first 16 bytes, with no salt and no info.
fn expand(secret: &[u8], key: &mut [u8; BLOCK]) -> Option<()> {
    struct Length;
    impl ring::hkdf::KeyType for Length {
        fn len(&self) -> usize {
            BLOCK
        }
    }
    ring::hkdf::Salt::new(ring::hkdf::HKDF_SHA256, &[])
        .extract(secret)
        .expand(&[], Length)
        .ok()?
        .fill(key)
        .ok()
}

/// AES-128-CBC with PKCS#7 padding. The plain text's buffer becomes the encrypted one,
/// so no plain copy is left.
fn encrypt(key: &[u8; BLOCK], iv: &[u8; BLOCK], plain: &[u8]) -> Vec<u8> {
    let pad = BLOCK - plain.len() % BLOCK;
    let mut data = Vec::with_capacity(plain.len() + pad);
    data.extend_from_slice(plain);
    data.resize(plain.len() + pad, pad as u8);
    let mut cipher = cbc::Encryptor::<aes::Aes128>::new(
        GenericArray::from_slice(key),
        GenericArray::from_slice(iv),
    );
    for block in data.as_chunks_mut::<BLOCK>().0 {
        cipher.encrypt_block_mut(GenericArray::from_mut_slice(block));
    }
    data
}

/// One `name=base64` line of an exchange text.
fn field(text: &str, name: &str) -> Option<Vec<u8>> {
    if text.len() > MAX_TEXT {
        return None;
    }
    let mut lines = text.lines().map(str::trim);
    if lines.next()? != HEADER {
        return None;
    }
    lines
        .filter_map(|l| l.split_once('='))
        .find(|(n, _)| n.trim() == name)
        .and_then(|(_, value)| BASE64_STANDARD.decode(value.trim()).ok())
}

/// The keyring's side, for tests: what a Secret Service does with the answer.
#[cfg(test)]
pub fn open(exchange: &Exchange, answer: &str) -> Option<Vec<u8>> {
    use aes::cipher::BlockDecryptMut;
    let shared = exchange.receive(answer)?;
    let mut data = field(answer, "secret")?;
    let iv = field(answer, "iv")?;
    if data.is_empty() || data.len() % BLOCK != 0 || iv.len() != BLOCK {
        return None;
    }
    let mut cipher = cbc::Decryptor::<aes::Aes128>::new(
        GenericArray::from_slice(&shared.0.0),
        GenericArray::from_slice(&iv),
    );
    for block in data.as_chunks_mut::<BLOCK>().0 {
        cipher.decrypt_block_mut(GenericArray::from_mut_slice(block));
    }
    let pad = usize::from(*data.last()?);
    if pad == 0 || pad > BLOCK {
        return None;
    }
    data.truncate(data.len() - pad);
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made with an independent model (Python's own integers and hmac, OpenSSL's AES).
    const PRIVATE: &str = "c3dc68f1e8d42c7d93a7997f024975ec078b834af5d1e76417901fb38fb53aa3992d6aa9db29a359643cbca3a9d8fa8897ac2ca4bb8d2053e9e115dab6b74f679a7432a48d57e5c2b2336a3d8b91f5224d7837e035b0a138d1faa815013084d3aba5f0ae682f32c1b655fcbea20c50d2aca9b3d7052c7b98562ab08bbabe35b110f0f2ec7af00653273776f49774bf152629a0b311778e8ede04d54401f8d5207239aae78d45ab6751fcc8f556d7c3ab7d66794b312dc43d50d1c8c83bb5b026";
    const PEER: &str = "e47c61057e2ac167a4f2596d5e90a7add10f29c3a1bbc12e90665b0cc8aa3eb91ee2f6aa9a7fa1d3a191fb874d6398131808c1a76ecbec87e51c5b7f16e32a6e49e5531b45ed9dd50514854543e38bf8546e7060c940f28df19f02c49b900ab3e50c00b4ee7adb5f910acf682075bc6a41d409a61bbf345fdfa6ac3ef16ce64237273b32288595fd679dbf0811a8d4c3d3da7028da323b3f1491c7e7dfc62e45871f1a191e9690eb7938706faba67dbbc806d6c90b6fb5867f4f08a6f7933632";
    /// A peer whose shared number starts with a zero byte, which the key keeps.
    const PEER_ZERO: &str = "d5faebd93e33d770e35d231f631cabb7d6ec533d3ddcdae37e18eeb322f5028d919444a867b818e0d92fbe623558073d9399d6ecfac6a3f0d1ef0e944e088eed01d74c75e9442e0c37296ab312b82bcc67c2b3841587d7f4fb0c0b15346cd994f32e104173a82d020e4eadf79f75b458857de54948b5287c0007fcc91127eb52c549a65c6cad6ab0c0019c83308e4919c3205d81b8a2ee34de6dd2b23c0795ccea2e8e3f2110b332e192cbfb6eccfabbbe62ec7254eeb91ae47c61057e2ac167";

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    fn known() -> Exchange {
        Exchange::with_private(hex(PRIVATE).try_into().unwrap())
    }

    fn from_peer(public: &[u8]) -> String {
        format!("[sx-aes-1]\npublic={}\n", BASE64_STANDARD.encode(public))
    }

    #[test]
    fn it_agrees_with_an_independent_model() {
        let ours = known();
        let digest = ring::digest::digest(&ring::digest::SHA256, &ours.public);
        assert_eq!(
            digest.as_ref(),
            hex("cf3ebb03873598ae1e253580e55f7322afcf19610c936e3e5533b3ac542c3de7")
        );
        for (peer, key) in [
            (PEER, "dd0d60d87106a072abbec1019a4f755b"),
            (PEER_ZERO, "6c4063a3c52d6007be20cc84cd4bd7cd"),
        ] {
            let shared = ours.receive(&from_peer(&hex(peer))).unwrap();
            assert_eq!(shared.0.0.to_vec(), hex(key));
        }
        let iv: [u8; 16] = std::array::from_fn(|i| i as u8);
        let key = hex("dd0d60d87106a072abbec1019a4f755b").try_into().unwrap();
        assert_eq!(
            encrypt(&key, &iv, "blåbær".as_bytes()),
            hex("413de81f9c0c6d6fe29f7711a90b4634")
        );
    }

    #[test]
    fn a_password_arrives_at_every_length() {
        let (ours, theirs) = (Exchange::new().unwrap(), Exchange::new().unwrap());
        let shared = ours.receive(&theirs.begin()).unwrap();
        for n in [0, 1, 15, 16, 17, 31, 32, 1024] {
            let secret = vec![b'x'; n];
            let answer = ours.send(&shared, &secret).unwrap();
            assert_eq!(open(&theirs, &answer).as_deref(), Some(&secret[..]), "{n}");
        }
        // Never the same bytes twice, never the password itself.
        let (a, b) = (
            ours.send(&shared, b"made-up-secret").unwrap(),
            ours.send(&shared, b"made-up-secret").unwrap(),
        );
        assert_ne!(a, b);
        assert!(!a.contains("made-up"));
        assert!(!a.contains(&BASE64_STANDARD.encode("made-up-secret")));
    }

    #[test]
    fn keys_anybody_could_guess_are_refused() {
        let ours = known();
        let prime = hex(PRIME);
        let mut last = prime.clone();
        *last.last_mut().unwrap() -= 1;
        for bad in [
            vec![0],
            vec![1],
            last,
            prime,
            vec![0xff; SIZE],
            vec![1; 193],
        ] {
            assert!(ours.receive(&from_peer(&bad)).is_none());
        }
        // Leading zeros are only another spelling.
        let mut padded = vec![0; 8];
        padded.extend(hex(PEER));
        assert!(ours.receive(&from_peer(&padded)).is_some());
    }

    #[test]
    fn text_that_is_no_exchange_is_refused() {
        let ours = known();
        let long = format!("{}{}", from_peer(&hex(PEER)), "x".repeat(MAX_TEXT));
        for bad in [
            "",
            "[sx-aes-1]",
            "public=AAAA",
            "[sx-aes-2]\npublic=AAAA",
            "[sx-aes-1]\npublic=!!!",
            "[sx-aes-1]\npublic=",
            "[sx-aes-1]\nsecret=AAAA",
            &long,
        ] {
            assert!(ours.receive(bad).is_none());
        }
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]
        #[test]
        fn no_text_panics(text in ".{0,300}") {
            let _ = field(&text, "public");
            let _ = field(&format!("{HEADER}\n{text}"), "public");
        }
    }
}
