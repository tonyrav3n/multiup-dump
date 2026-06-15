use anyhow::{anyhow, bail, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use flate2::read::DeflateDecoder;
use std::io::Read;

use aes_gcm::aead::consts::{U12, U16};
use aes_gcm::aead::generic_array::GenericArray;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::aes::Aes256;
use aes_gcm::{Aes256Gcm, AesGcm};

use pbkdf2::pbkdf2_hmac;
use sha2::Sha256;

pub async fn fetch_and_decrypt(url: &str, password: Option<&str>) -> Result<String> {
    let (base_url, fragment) = url
        .split_once('#')
        .ok_or_else(|| anyhow!("URL has no '#' fragment"))?;

    let fragment = fragment.strip_prefix('-').unwrap_or(fragment);

    let client = reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (compatible; multiup-dump/0.2)")
        .build()?;

    let response = client
        .get(base_url)
        .header("X-Requested-With", "JSONHttpRequest")
        .send()
        .await?;

    if !response.status().is_success() {
        bail!("PrivateBin server returned HTTP {}", response.status());
    }

    let json: serde_json::Value = response.json().await?;

    if json["status"].as_i64() == Some(1) {
        bail!("PrivateBin API error: {}", json["message"].as_str().unwrap_or("unknown error"));
    }

    let version = json["v"].as_u64().unwrap_or(1);

    let key_bytes = bs58::decode(fragment).into_vec()?;

    let plaintext = if version == 2 {
        decrypt_v2(&json, &key_bytes, password)?
    } else {
        decrypt_v1(&json, &key_bytes, password)?
    };

    let inner: serde_json::Value = serde_json::from_str(&plaintext)?;

    let paste_text = inner["paste"]
        .as_str()
        .ok_or_else(|| anyhow!("Decrypted paste has no 'paste' field"))?
        .to_string();

    Ok(paste_text)
}

fn decrypt_v2(json: &serde_json::Value, key_bytes: &[u8], password: Option<&str>) -> Result<String> {
    let adata = &json["adata"];
    let crypto_params = adata.get(0).and_then(|v| v.as_array()).unwrap();

    let iv_b64 = crypto_params.get(0).and_then(|v| v.as_str()).unwrap();
    let salt_b64 = crypto_params.get(1).and_then(|v| v.as_str()).unwrap();
    let iterations = crypto_params.get(2).and_then(|v| v.as_u64()).unwrap() as u32;
    let key_size_bits = crypto_params.get(3).and_then(|v| v.as_u64()).unwrap_or(256) as usize;
    let compression = crypto_params.get(7).and_then(|v| v.as_str()).unwrap_or("zlib");

    let iv = BASE64.decode(iv_b64)?;
    let salt = BASE64.decode(salt_b64)?;

    let key_size_bytes = key_size_bits / 8;
    let mut passphrase = key_bytes.to_vec();
    if let Some(pwd) = password {
        passphrase.extend_from_slice(pwd.as_bytes());
    }

    let mut derived_key = vec![0u8; key_size_bytes];
    pbkdf2_hmac::<Sha256>(&passphrase, &salt, iterations, &mut derived_key);

    let ct_b64 = json["ct"].as_str().unwrap();
    let ciphertext = BASE64.decode(ct_b64)?;

    let aad = serde_json::to_string(adata)?;

    let plaintext_bytes = aes_gcm_decrypt(&derived_key, &iv, &ciphertext, aad.as_bytes())?;

    decompress(&plaintext_bytes, compression)
}

fn decrypt_v1(json: &serde_json::Value, key_bytes: &[u8], password: Option<&str>) -> Result<String> {
    let ct_b64 = json["ct"].as_str().or_else(|| json["data"].as_str()).unwrap();

    let mut passphrase_str = BASE64.encode(key_bytes);
    if let Some(pwd) = password {
        use sha2::Digest;
        let hash = sha2::Sha256::digest(pwd.as_bytes());
        let hash_hex: String = hash.iter().map(|b| format!("{:02x}", b)).collect();
        passphrase_str.push_str(&hash_hex);
    }

    let cipher_data = json.get("ct").map(|_| json).unwrap_or(json);

    let iv_b64 = cipher_data["iv"].as_str().unwrap();
    let salt_b64 = cipher_data["salt"].as_str().unwrap();
    let iterations = cipher_data["iter"].as_u64().unwrap_or(10000) as u32;
    let key_size_bits = cipher_data["ks"].as_u64().unwrap_or(256) as usize;
    let compression = cipher_data["adata"].as_str().unwrap_or("none");

    let iv = BASE64.decode(iv_b64)?;
    let salt = BASE64.decode(salt_b64)?;

    let key_size_bytes = key_size_bits / 8;
    let mut derived_key = vec![0u8; key_size_bytes];
    pbkdf2_hmac::<Sha256>(passphrase_str.as_bytes(), &salt, iterations, &mut derived_key);

    let ciphertext = BASE64.decode(ct_b64)?;

    let plaintext_bytes = aes_gcm_decrypt(&derived_key, &iv, &ciphertext, b"")?;

    let compression_type = if compression.contains("deflate") || compression.is_empty() {
        "rawdeflate"
    } else {
        compression
    };

    decompress(&plaintext_bytes, compression_type)
}

fn aes_gcm_decrypt(key: &[u8], iv: &[u8], ciphertext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    match iv.len() {
        12 => {
            let cipher = Aes256Gcm::new_from_slice(key).unwrap();
            let nonce = GenericArray::<u8, U12>::from_slice(iv);
            cipher.decrypt(nonce, Payload { msg: ciphertext, aad }).map_err(|_| anyhow!("GCM mismatch"))
        }
        16 => {
            type Aes256GcmU16 = AesGcm<Aes256, U16>;
            let cipher = Aes256GcmU16::new_from_slice(key).unwrap();
            let nonce = GenericArray::<u8, U16>::from_slice(iv);
            cipher.decrypt(nonce, Payload { msg: ciphertext, aad }).map_err(|_| anyhow!("GCM mismatch"))
        }
        n => bail!("Unexpected IV length: {}", n),
    }
}

fn decompress(data: &[u8], compression: &str) -> Result<String> {
    match compression {
        "zlib" | "rawdeflate" | "" => {
            let mut decoder = DeflateDecoder::new(data);
            let mut out = String::new();
            decoder.read_to_string(&mut out)?;
            Ok(out)
        }
        "none" => Ok(String::from_utf8(data.to_vec())?),
        other => bail!("Unknown compression type: '{}'", other),
    }
}
