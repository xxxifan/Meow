use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{anyhow, Result};
use hmac::{Hmac, Mac};
use p256::ecdh::EphemeralSecret;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::PublicKey;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

type HmacSha256 = Hmac<Sha256>;

/// 共享配对根密钥（PoC 预置，后续可扩展为二维码/SPAKE2 动态配对写入系统凭证库）
pub const MASTER_KEY: &[u8] = b"cross-sync-poc-wake-key-2026-v01";
pub const WAKE_WINDOW_SECS: u64 = 30;

pub fn current_time_window() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / WAKE_WINDOW_SECS
}

pub fn compute_rolling_tag(window: u64) -> [u8; 8] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(MASTER_KEY).expect("valid key");
    mac.update(&window.to_be_bytes());
    let out = mac.finalize().into_bytes();
    let mut tag = [0u8; 8];
    tag.copy_from_slice(&out[..8]);
    tag
}

pub fn verify_rolling_tag(tag: &[u8]) -> bool {
    if tag.len() != 8 {
        return false;
    }
    let w = current_time_window();
    [w.saturating_sub(1), w, w.saturating_add(1)]
        .iter()
        .any(|&cand| compute_rolling_tag(cand).as_slice() == tag)
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex::encode(h.finalize())
}

pub fn random_bytes_32() -> [u8; 32] {
    let mut b = [0u8; 32];
    OsRng.fill_bytes(&mut b);
    b
}

pub fn compute_handshake_mac(role: &[u8], pub_uncompressed: &[u8], nonce: &[u8]) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(MASTER_KEY).expect("valid key");
    mac.update(role);
    mac.update(pub_uncompressed);
    mac.update(nonce);
    let out = mac.finalize().into_bytes();
    let mut res = [0u8; 32];
    res.copy_from_slice(&out);
    res
}

fn hkdf_extract(salt: &[u8], ikm: &[u8]) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(salt).expect("valid salt");
    mac.update(ikm);
    let out = mac.finalize().into_bytes();
    let mut prk = [0u8; 32];
    prk.copy_from_slice(&out);
    prk
}

fn hkdf_expand_32(prk: &[u8; 32], info: &[u8]) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(prk).expect("valid prk");
    mac.update(info);
    mac.update(&[0x01]);
    let out = mac.finalize().into_bytes();
    let mut okm = [0u8; 32];
    okm.copy_from_slice(&out);
    okm
}

pub struct EphemeralKeyPair {
    secret: EphemeralSecret,
    pub public_uncompressed: Vec<u8>,
    pub nonce: [u8; 32],
}

impl EphemeralKeyPair {
    pub fn generate() -> Self {
        let secret = EphemeralSecret::random(&mut OsRng);
        let pub_key = secret.public_key();
        let encoded = pub_key.to_encoded_point(false); // 65 bytes: 0x04 || X(32) || Y(32)
        Self {
            secret,
            public_uncompressed: encoded.as_bytes().to_vec(),
            nonce: random_bytes_32(),
        }
    }

    pub fn derive_server_session(
        self,
        client_pub_bytes: &[u8],
        client_nonce: &[u8],
    ) -> Result<E2eeSession> {
        let peer_pub = PublicKey::from_sec1_bytes(client_pub_bytes)
            .map_err(|e| anyhow!("无效的客户端 P-256 公钥: {}", e))?;
        let shared = self.secret.diffie_hellman(&peer_pub);
        let mut ikm = Vec::with_capacity(32 + client_nonce.len() + 32);
        ikm.extend_from_slice(shared.raw_secret_bytes().as_slice());
        ikm.extend_from_slice(client_nonce);
        ikm.extend_from_slice(&self.nonce);

        let prk = hkdf_extract(MASTER_KEY, &ikm);
        let key_c2s = hkdf_expand_32(&prk, b"crosssync-c2s-v2");
        let key_s2c = hkdf_expand_32(&prk, b"crosssync-s2c-v2");

        Ok(E2eeSession::new(key_s2c, key_c2s, *b"S2C\0", *b"C2S\0"))
    }

    #[allow(dead_code)]
    pub fn derive_client_session(
        self,
        server_pub_bytes: &[u8],
        server_nonce: &[u8],
    ) -> Result<E2eeSession> {
        let peer_pub = PublicKey::from_sec1_bytes(server_pub_bytes)
            .map_err(|e| anyhow!("无效的服务端 P-256 公钥: {}", e))?;
        let shared = self.secret.diffie_hellman(&peer_pub);
        let mut ikm = Vec::with_capacity(32 + 32 + server_nonce.len());
        ikm.extend_from_slice(shared.raw_secret_bytes().as_slice());
        ikm.extend_from_slice(&self.nonce);
        ikm.extend_from_slice(server_nonce);

        let prk = hkdf_extract(MASTER_KEY, &ikm);
        let key_c2s = hkdf_expand_32(&prk, b"crosssync-c2s-v2");
        let key_s2c = hkdf_expand_32(&prk, b"crosssync-s2c-v2");

        Ok(E2eeSession::new(key_c2s, key_s2c, *b"C2S\0", *b"S2C\0"))
    }
}

/// 双向独立密钥 + 严格自增防重放 AES-256-GCM 会话
pub struct E2eeSession {
    tx_cipher: Aes256Gcm,
    rx_cipher: Aes256Gcm,
    tx_prefix: [u8; 4],
    rx_prefix: [u8; 4],
    tx_seq: u64,
    rx_max_seq: u64,
    rx_started: bool,
}

impl E2eeSession {
    fn new(tx_key: [u8; 32], rx_key: [u8; 32], tx_prefix: [u8; 4], rx_prefix: [u8; 4]) -> Self {
        Self {
            tx_cipher: Aes256Gcm::new_from_slice(&tx_key).expect("32B AES key"),
            rx_cipher: Aes256Gcm::new_from_slice(&rx_key).expect("32B AES key"),
            tx_prefix,
            rx_prefix,
            tx_seq: 1,
            rx_max_seq: 0,
            rx_started: false,
        }
    }

    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<(u64, Vec<u8>)> {
        let seq = self.tx_seq;
        self.tx_seq = self.tx_seq.checked_add(1).ok_or_else(|| anyhow!("seq overflow"))?;

        let mut nonce_bytes = [0u8; 12];
        nonce_bytes[0..4].copy_from_slice(&self.tx_prefix);
        nonce_bytes[4..12].copy_from_slice(&seq.to_be_bytes());
        let nonce = Nonce::from_slice(&nonce_bytes);
        let aad = seq.to_be_bytes();

        let ct = self
            .tx_cipher
            .encrypt(nonce, Payload { msg: plaintext, aad: &aad })
            .map_err(|_| anyhow!("AES-256-GCM 加密失败"))?;
        Ok((seq, ct))
    }

    pub fn decrypt(&mut self, seq: u64, ciphertext: &[u8]) -> Result<Vec<u8>> {
        if self.rx_started && seq <= self.rx_max_seq {
            return Err(anyhow!("检测到重放或乱序帧: seq={} <= {}", seq, self.rx_max_seq));
        }

        let mut nonce_bytes = [0u8; 12];
        nonce_bytes[0..4].copy_from_slice(&self.rx_prefix);
        nonce_bytes[4..12].copy_from_slice(&seq.to_be_bytes());
        let nonce = Nonce::from_slice(&nonce_bytes);
        let aad = seq.to_be_bytes();

        let pt = self
            .rx_cipher
            .decrypt(nonce, Payload { msg: ciphertext, aad: &aad })
            .map_err(|_| anyhow!("AES-256-GCM 解密或鉴权失败"))?;

        self.rx_started = true;
        self.rx_max_seq = seq;
        Ok(pt)
    }
}
