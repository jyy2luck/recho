use aes::{Aes128, Aes192, Aes256};
use base64::{Engine, engine::general_purpose::STANDARD};
use cbc::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
use rquickjs::{Ctx, Exception, Object, Result, function::Func};

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let crypto = Object::new(ctx.clone())?;
    crypto.set("aesCbcEncrypt", Func::from(encrypt))?;
    crypto.set("aesCbcDecrypt", Func::from(decrypt))?;
    ctx.globals().set("rechoCrypto", crypto)
}

fn encrypt(ctx: Ctx<'_>, key: String, iv: String, body: String, binary: bool) -> Result<String> {
    let body = body_bytes(&ctx, body, binary)?;
    cbc::<true>(&ctx, key.as_bytes(), iv.as_bytes(), &body)
}

fn decrypt(ctx: Ctx<'_>, key: String, iv: String, body: String, binary: bool) -> Result<String> {
    let body = body_bytes(&ctx, body, binary)?;
    let encoded = std::str::from_utf8(&body)
        .map_err(|_| Exception::throw_message(&ctx, "AES-CBC expects Base64 ciphertext"))?;
    let ciphertext = STANDARD
        .decode(encoded.trim())
        .map_err(|_| Exception::throw_message(&ctx, "AES-CBC expects Base64 ciphertext"))?;
    cbc::<false>(&ctx, key.as_bytes(), iv.as_bytes(), &ciphertext)
}

fn body_bytes(ctx: &Ctx<'_>, body: String, binary: bool) -> Result<Vec<u8>> {
    if binary {
        STANDARD
            .decode(body)
            .map_err(|_| Exception::throw_message(ctx, "Invalid bodyBase64"))
    } else {
        Ok(body.into_bytes())
    }
}

fn cbc<const ENCRYPT: bool>(ctx: &Ctx<'_>, key: &[u8], iv: &[u8], data: &[u8]) -> Result<String> {
    if iv.len() != 16 {
        return Err(Exception::throw_message(
            ctx,
            "AES-CBC requires a 16-byte IV",
        ));
    }
    let result = match key.len() {
        16 => transform::<cbc::Encryptor<Aes128>, cbc::Decryptor<Aes128>, ENCRYPT>(key, iv, data),
        24 => transform::<cbc::Encryptor<Aes192>, cbc::Decryptor<Aes192>, ENCRYPT>(key, iv, data),
        32 => transform::<cbc::Encryptor<Aes256>, cbc::Decryptor<Aes256>, ENCRYPT>(key, iv, data),
        _ => {
            return Err(Exception::throw_message(
                ctx,
                "AES requires a 16-, 24-, or 32-byte key",
            ));
        }
    };
    result
        .map(|bytes| STANDARD.encode(bytes))
        .ok_or_else(|| Exception::throw_message(ctx, "AES-CBC decryption failed"))
}

fn transform<E, D, const ENCRYPT: bool>(key: &[u8], iv: &[u8], data: &[u8]) -> Option<Vec<u8>>
where
    E: KeyIvInit + BlockEncryptMut,
    D: KeyIvInit + BlockDecryptMut,
{
    if ENCRYPT {
        Some(
            E::new_from_slices(key, iv)
                .ok()?
                .encrypt_padded_vec_mut::<Pkcs7>(data),
        )
    } else {
        D::new_from_slices(key, iv)
            .ok()?
            .decrypt_padded_vec_mut::<Pkcs7>(data)
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rquickjs::{Context, Runtime};

    #[test]
    fn javascript_aes_cbc_matches_known_vectors_and_checks_input() {
        let runtime = Runtime::new().unwrap();
        Context::full(&runtime).unwrap().with(|ctx| {
            install(&ctx).unwrap();
            ctx.eval::<(), _>(r#"
                const iv = "1234567812345678";
                const bodyBase64 = "AP8XKQo=";
                for (const [length, expected] of [
                    [16, "z7dAqbnD/qvuK36QIdsHAA=="],
                    [24, "+jjZhDoW0cU8Bpr5fvOhSw=="],
                    [32, "PKCdZNQvgx7gZ0Lg1Gu9jg=="],
                ]) {
                    const key = iv.repeat(2).slice(0, length);
                    if (rechoCrypto.aesCbcEncrypt(key, iv, bodyBase64, true) !== expected ||
                        rechoCrypto.aesCbcDecrypt(key, iv, " " + expected + "\n", false) !== bodyBase64) {
                        throw new Error("AES-CBC vector mismatch");
                    }
                }
            "#).unwrap();
            for (source, expected) in [
                ("rechoCrypto.aesCbcEncrypt(iv, 'short', 'test', false)", "16-byte IV"),
                ("rechoCrypto.aesCbcEncrypt('short', iv, 'test', false)", "16-, 24-, or 32-byte key"),
                ("rechoCrypto.aesCbcDecrypt(iv, iv, 'AA==', false)", "decryption failed"),
            ] {
                assert!(ctx.eval::<String, _>(source).is_err());
                let error = ctx.catch().into_exception().unwrap().message().unwrap();
                assert!(error.contains(expected), "{error}");
            }
        });
    }
}
