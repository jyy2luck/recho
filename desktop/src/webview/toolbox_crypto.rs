use aes::{Aes128, Aes192, Aes256};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cbc::cipher::{
    Block, BlockCipher, BlockDecrypt, BlockDecryptMut, BlockEncrypt, BlockEncryptMut,
    BlockSizeUser, KeyInit, KeyIvInit, block_padding::Pkcs7, consts::U16,
};
use serde::Deserialize;
use sha2::{
    Digest, Sha224, Sha256, Sha384, Sha512, digest::core_api::BlockSizeUser as DigestBlockSize,
};

#[derive(Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub(super) enum Operation {
    Hash {
        algorithm: Algorithm,
        text: String,
        input: Encoding,
        output: Encoding,
    },
    Hmac {
        algorithm: Algorithm,
        text: String,
        input: Encoding,
        key: String,
        key_encoding: Encoding,
        output: Encoding,
    },
    Aes {
        mode: Mode,
        decrypt: bool,
        text: String,
        input: Encoding,
        output: Encoding,
        key: String,
        key_encoding: Encoding,
        iv: String,
        iv_encoding: Encoding,
    },
}

#[derive(Deserialize)]
pub(super) enum Algorithm {
    Md5,
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Encoding {
    Text,
    Hex,
    Base64,
}

impl Encoding {
    fn decode(self, input: &str) -> Result<Vec<u8>, &'static str> {
        match self {
            Self::Text => Ok(input.as_bytes().to_vec()),
            Self::Base64 => {
                let encoded: String = input.split_ascii_whitespace().collect();
                STANDARD.decode(encoded).map_err(|_| "Base64 编码无效")
            }
            Self::Hex => {
                let encoded: Vec<_> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
                if !encoded.len().is_multiple_of(2) {
                    return Err("Hex 需要成对的十六进制数字");
                }
                encoded
                    .chunks_exact(2)
                    .map(|pair| {
                        let upper = char::from(pair[0]).to_digit(16).ok_or("Hex 编码无效")?;
                        let lower = char::from(pair[1]).to_digit(16).ok_or("Hex 编码无效")?;
                        Ok((upper * 16 + lower) as u8)
                    })
                    .collect()
            }
        }
    }

    fn encode(self, bytes: Vec<u8>) -> Result<String, &'static str> {
        match self {
            Self::Text => {
                String::from_utf8(bytes).map_err(|_| "结果不是有效的 UTF-8，可改用 Hex 或 Base64")
            }
            Self::Base64 => Ok(STANDARD.encode(bytes)),
            Self::Hex => Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect()),
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Mode {
    Cbc,
    Ecb,
    Gcm,
}

pub(super) fn run(operation: Operation) -> Result<String, &'static str> {
    match operation {
        Operation::Hash {
            algorithm,
            text,
            input,
            output,
        } => output.encode(algorithm.hash(&input.decode(&text)?)),
        Operation::Hmac {
            algorithm,
            text,
            input,
            key,
            key_encoding,
            output,
        } => output.encode(algorithm.hmac(&key_encoding.decode(&key)?, &input.decode(&text)?)),
        Operation::Aes {
            mode,
            decrypt,
            text,
            input,
            output,
            key,
            key_encoding,
            iv,
            iv_encoding,
        } => {
            let data = input.decode(&text)?;
            let key = key_encoding.decode(&key)?;
            let iv = if matches!(mode, Mode::Ecb) {
                Vec::new()
            } else {
                iv_encoding.decode(&iv)?
            };
            output.encode(aes(mode, decrypt, &key, &iv, data)?)
        }
    }
}

impl Algorithm {
    fn hash(self, bytes: &[u8]) -> Vec<u8> {
        match self {
            Self::Md5 => md5::Md5::digest(bytes).to_vec(),
            Self::Sha1 => sha1::Sha1::digest(bytes).to_vec(),
            Self::Sha224 => Sha224::digest(bytes).to_vec(),
            Self::Sha256 => Sha256::digest(bytes).to_vec(),
            Self::Sha384 => Sha384::digest(bytes).to_vec(),
            Self::Sha512 => Sha512::digest(bytes).to_vec(),
        }
    }

    fn hmac(self, key: &[u8], data: &[u8]) -> Vec<u8> {
        use ring::hmac;
        let algorithm = match self {
            Self::Md5 => return hmac_legacy::<md5::Md5>(key, data),
            Self::Sha224 => return hmac_legacy::<Sha224>(key, data),
            Self::Sha1 => hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
            Self::Sha256 => hmac::HMAC_SHA256,
            Self::Sha384 => hmac::HMAC_SHA384,
            Self::Sha512 => hmac::HMAC_SHA512,
        };
        hmac::sign(&hmac::Key::new(algorithm, key), data)
            .as_ref()
            .to_vec()
    }
}

// RFC 2104 construction for the algorithms unavailable through ring.
fn hmac_legacy<D: Digest + DigestBlockSize>(key: &[u8], data: &[u8]) -> Vec<u8> {
    use sha2::digest::typenum::Unsigned;
    let block_len = D::BlockSize::USIZE;
    let key = if key.len() > block_len {
        D::digest(key).to_vec()
    } else {
        key.to_vec()
    };
    let pad = |byte| {
        let mut bytes = vec![byte; block_len];
        for (slot, key) in bytes.iter_mut().zip(&key) {
            *slot ^= key;
        }
        bytes
    };
    let inner = D::new()
        .chain_update(pad(0x36))
        .chain_update(data)
        .finalize();
    D::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .to_vec()
}

fn aes(
    mode: Mode,
    decrypt: bool,
    key: &[u8],
    iv: &[u8],
    data: Vec<u8>,
) -> Result<Vec<u8>, &'static str> {
    if matches!(mode, Mode::Gcm) {
        use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
        let algorithm = match key.len() {
            16 => &aead::AES_128_GCM,
            32 => &aead::AES_256_GCM,
            _ => return Err("AES-GCM 密钥必须为 16 或 32 字节"),
        };
        let nonce =
            Nonce::try_assume_unique_for_key(iv).map_err(|_| "AES-GCM 的 Nonce 必须为 12 字节")?;
        let cipher = LessSafeKey::new(UnboundKey::new(algorithm, key).map_err(|_| "AES 密钥无效")?);
        let mut data = data;
        if decrypt {
            let length = cipher
                .open_in_place(nonce, Aad::empty(), &mut data)
                .map_err(|_| "AES 解密失败，请检查密钥、Nonce 和密文")?
                .len();
            data.truncate(length);
        } else {
            cipher
                .seal_in_place_append_tag(nonce, Aad::empty(), &mut data)
                .map_err(|_| "AES 加密失败")?;
        }
        return Ok(data);
    }
    if matches!(mode, Mode::Cbc) && iv.len() != 16 {
        return Err("AES-CBC 的 IV 必须为 16 字节");
    }
    match key.len() {
        16 => aes_blocks::<Aes128>(mode, decrypt, key, iv, &data),
        24 => aes_blocks::<Aes192>(mode, decrypt, key, iv, &data),
        32 => aes_blocks::<Aes256>(mode, decrypt, key, iv, &data),
        _ => Err("AES 密钥必须为 16、24 或 32 字节"),
    }
}

fn aes_blocks<C>(
    mode: Mode,
    decrypt: bool,
    key: &[u8],
    iv: &[u8],
    data: &[u8],
) -> Result<Vec<u8>, &'static str>
where
    C: BlockSizeUser<BlockSize = U16> + BlockCipher + BlockEncrypt + BlockDecrypt + KeyInit,
{
    const BAD_CIPHERTEXT: &str = "AES 解密失败，请检查密钥、IV 和密文";
    if matches!(mode, Mode::Cbc) {
        return if decrypt {
            cbc::Decryptor::<C>::new_from_slices(key, iv)
                .map_err(|_| BAD_CIPHERTEXT)?
                .decrypt_padded_vec_mut::<Pkcs7>(data)
                .map_err(|_| BAD_CIPHERTEXT)
        } else {
            Ok(cbc::Encryptor::<C>::new_from_slices(key, iv)
                .map_err(|_| "AES 密钥无效")?
                .encrypt_padded_vec_mut::<Pkcs7>(data))
        };
    }
    let cipher = C::new_from_slice(key).map_err(|_| "AES 密钥无效")?;
    let mut output = data.to_vec();
    if decrypt {
        if output.is_empty() || !output.len().is_multiple_of(16) {
            return Err(BAD_CIPHERTEXT);
        }
        for chunk in output.chunks_exact_mut(16) {
            cipher.decrypt_block(Block::<C>::from_mut_slice(chunk));
        }
        use cbc::cipher::block_padding::Padding;
        let length = Pkcs7::unpad(Block::<C>::from_slice(&output[output.len() - 16..]))
            .map_err(|_| BAD_CIPHERTEXT)?
            .len();
        output.truncate(output.len() - 16 + length);
    } else {
        let pad = 16 - output.len() % 16;
        output.resize(output.len() + pad, pad as u8);
        for chunk in output.chunks_exact_mut(16) {
            cipher.encrypt_block(Block::<C>::from_mut_slice(chunk));
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_and_hmac_match_known_vectors() {
        assert_eq!(
            Encoding::Hex.encode(Algorithm::Md5.hash(b"abc")).unwrap(),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        assert_eq!(
            Encoding::Hex
                .encode(Algorithm::Sha256.hmac(&[0x0b; 20], b"Hi There"))
                .unwrap(),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            Encoding::Hex
                .encode(Algorithm::Sha224.hmac(&[0x0b; 20], b"Hi There"))
                .unwrap(),
            "896fb1128abbdf196832107cd49df33f47b4b1169912ba4f53684b22"
        );
        assert_eq!(
            Encoding::Hex
                .encode(Algorithm::Md5.hmac(&[0x0b; 16], b"Hi There"))
                .unwrap(),
            "9294727a3638bb1c13f48ef8158bfc9d"
        );
    }

    #[test]
    fn aes_modes_match_vectors_and_reject_bad_input() {
        let key = b"1234567812345678";
        let data = vec![0, 255, 23, 41, 10];
        let encrypted = aes(Mode::Cbc, false, key, key, data.clone()).unwrap();
        assert_eq!(STANDARD.encode(&encrypted), "z7dAqbnD/qvuK36QIdsHAA==");
        assert_eq!(aes(Mode::Cbc, true, key, key, encrypted).unwrap(), data);
        let encrypted = aes(Mode::Ecb, false, key, b"", data.clone()).unwrap();
        assert_eq!(aes(Mode::Ecb, true, key, b"", encrypted).unwrap(), data);
        let encrypted = aes(Mode::Gcm, false, &[0; 16], &[0; 12], vec![0; 16]).unwrap();
        assert_eq!(
            Encoding::Hex.encode(encrypted.clone()).unwrap(),
            "0388dace60b6a392f328c2b971b2fe78ab6e47d42cec13bdf53a67b21257bddf"
        );
        assert_eq!(
            aes(Mode::Gcm, true, &[0; 16], &[0; 12], encrypted).unwrap(),
            vec![0; 16]
        );
        assert!(aes(Mode::Ecb, true, key, b"", vec![0; 15]).is_err());
        assert!(aes(Mode::Cbc, false, key, b"", vec![]).is_err());
        assert!(aes(Mode::Gcm, false, key, b"", vec![]).is_err());
        assert!(Encoding::Hex.decode("xyz").is_err());
    }
}
