//! 真实密码学原语（SHA-256 摘要、Ed25519 非对称签名、OS CSPRNG 随机令牌）。
//!
//! 本模块替换开发期占位（64 位非加密 FNV-1a 与硬编码对称密钥）：
//! - 客户端只持有受信公钥进行验签，私钥永不出现在客户端代码或二进制中；
//! - 摘要统一采用 SHA-256；
//! - 凭证令牌统一由操作系统 CSPRNG（getrandom）生成 256 位随机熵。

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
#[cfg(test)]
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn hex_to_bytes(hex: &str) -> Result<Vec<u8>, String> {
    let s = hex.trim();
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("请输入有效的十六进制字符".into());
    }
    if s.len() % 2 != 0 {
        return Err("十六进制长度必须为偶数".into());
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    for i in (0..s.len()).step_by(2) {
        let byte =
            u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| "十六进制字节无效".to_string())?;
        out.push(byte);
    }
    Ok(out)
}

/// 计算 SHA-256 十六进制摘要（64 个小写十六进制字符）。
pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    bytes_to_hex(&hasher.finalize())
}

/// 由操作系统 CSPRNG 生成带前缀的 256 位随机不透明令牌。
pub fn random_token(prefix: &str) -> Result<String, String> {
    let mut buf = [0u8; 32];
    getrandom::fill(&mut buf).map_err(|e| format!("OS 随机源不可用: {e}"))?;
    Ok(format!("{prefix}-{}", bytes_to_hex(&buf)))
}

/// 生成新的 Ed25519 签名密钥对（仅用于测试或离线签发工具）。
#[cfg(test)]
pub fn generate_ed25519_keypair() -> (SigningKey, String) {
    let mut secret = [0u8; 32];
    getrandom::fill(&mut secret).expect("OS CSPRNG 不可用");
    let signing = SigningKey::from_bytes(&secret);
    let pub_hex = bytes_to_hex(signing.verifying_key().as_bytes());
    (signing, pub_hex)
}

/// 使用 Ed25519 私钥签名并返回小写十六进制签名（128 字符 / 64 字节）。
#[cfg(test)]
pub fn ed25519_sign_hex(signing_key: &SigningKey, message: &[u8]) -> String {
    let sig: Signature = signing_key.sign(message);
    bytes_to_hex(&sig.to_bytes())
}

/// 使用受信 Ed25519 公钥（64 位十六进制）校验消息签名（128 位十六进制）。
pub(crate) fn validating_key(pubkey_hex: &str) -> Result<VerifyingKey, String> {
    let pk_arr: [u8; 32] = hex_to_bytes(pubkey_hex)?
        .try_into()
        .map_err(|_| "请核对企业公钥")?;
    let key = VerifyingKey::from_bytes(&pk_arr).map_err(|_| "请核对企业公钥")?;
    if key.is_weak() {
        return Err("请核对企业公钥".into());
    }
    Ok(key)
}

/// 只使用企业独立提供的受信公钥。
pub fn ed25519_verify_hex(
    pubkey_hex: &str,
    message: &[u8],
    signature_hex: &str,
) -> Result<(), String> {
    let verifying = validating_key(pubkey_hex)?;

    let sig_bytes = hex_to_bytes(signature_hex).map_err(|e| format!("签名格式错误: {e}"))?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| "Ed25519 签名必须为 64 字节".to_string())?;
    let sig = Signature::from_bytes(&sig_arr);

    verifying
        .verify(message, &sig)
        .map_err(|_| "Ed25519 签名校验失败".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_public_text_is_an_error() {
        assert!(hex_to_bytes("格式").is_err());
        assert!(hex_to_bytes(" 0a 00 ").is_err());
    }

    #[test]
    fn sha256_标准空串测试向量() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn ed25519_签名验签与防篡改防错公钥() {
        let (sk, pk_hex) = generate_ed25519_keypair();
        let (_, wrong_pk_hex) = generate_ed25519_keypair();
        let msg = b"enterprise-policy-v1";
        let sig = ed25519_sign_hex(&sk, msg);

        assert!(ed25519_verify_hex(&pk_hex, msg, &sig).is_ok());
        assert!(ed25519_verify_hex(&pk_hex, b"enterprise-policy-v2", &sig).is_err());
        assert!(ed25519_verify_hex(&wrong_pk_hex, msg, &sig).is_err());
        assert!(ed25519_verify_hex(&pk_hex, msg, "0000").is_err());
    }

    #[test]
    fn random_token_每次生成不同且含256位熵() {
        let t1 = random_token("tok").unwrap();
        let t2 = random_token("tok").unwrap();
        assert_ne!(t1, t2);
        assert!(t1.starts_with("tok-"));
        assert_eq!(t1.len(), "tok-".len() + 64);
    }

    #[test]
    fn 跨语言互通_node_enterprise_server签发ed25519策略可被rust验签() {
        // 由 services/enterprise-server/src/crypto.mjs 实际签发
        let pub_hex = "8528c05298918111d007d25332a724d78ffbe1d3362b194d4cb22b01fab65831";
        let msg = "rh-policy-v1|2026.12-工程-r1|工程|list_local_files,read_template_summary|s-weekly|2000000000000|1|1999999999000";
        let sig_hex = "5d4df021d8e4283f1e3af3ee8081762648ec704a2fd10ee87d0790a81feeea098aa94cf48239e69ca07597448830e78f51cd71c265ee82ef9b487501b69f4801";
        assert!(ed25519_verify_hex(pub_hex, msg.as_bytes(), sig_hex).is_ok());
        assert!(ed25519_verify_hex(pub_hex, format!("{msg}!").as_bytes(), sig_hex).is_err());
    }
}
