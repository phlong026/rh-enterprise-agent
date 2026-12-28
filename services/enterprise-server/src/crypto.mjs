// 与 Rust 端 apps/desktop/src-tauri/src/crypto.rs 完全互通的密码学工具：
// - SHA-256 小写十六进制
// - 256 位 OS CSPRNG 随机不透明令牌
// - Ed25519 原始 32 字节公钥 hex（64 字符）与 64 字节签名 hex（128 字符）

import {
  createHash,
  createPublicKey,
  generateKeyPairSync,
  randomBytes,
  sign,
  verify,
} from "node:crypto";

const ED25519_SPKI_PREFIX = Buffer.from("302a300506032b6570032100", "hex");

export function sha256Hex(input) {
  return createHash("sha256").update(input).digest("hex");
}

export function randomToken(prefix) {
  return `${prefix}-${randomBytes(32).toString("hex")}`;
}

export function generateEd25519Keypair() {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const spki = publicKey.export({ format: "der", type: "spki" });
  // SPKI DER 尾部 32 字节即为原始 Ed25519 公钥
  const rawPubHex = spki.subarray(spki.length - 32).toString("hex");
  return { privateKey, publicKey, publicKeyHex: rawPubHex };
}

export function signEd25519Hex(privateKey, message) {
  return sign(null, Buffer.from(message), privateKey).toString("hex");
}

export function verifyEd25519Hex(publicKeyHex, message, signatureHex) {
  const rawPub = Buffer.from(publicKeyHex, "hex");
  if (rawPub.length !== 32) return false;
  const sig = Buffer.from(signatureHex, "hex");
  if (sig.length !== 64) return false;
  const pubKey = createPublicKey({
    key: Buffer.concat([ED25519_SPKI_PREFIX, rawPub]),
    format: "der",
    type: "spki",
  });
  return verify(null, Buffer.from(message), pubKey, sig);
}

/** 与 Rust policy.rs::policy_canonical 完全一致 */
export function policyCanonical(p) {
  const tools = [...p.allowed_tools].sort().join(",");
  const skills = [...p.allowed_skills].sort().join(",");
  return `${p.policy_version}|${p.role}|${tools}|${skills}|${p.valid_until}|${p.revocation_seq}|${p.offline_lease_until}`;
}

/** 与 Rust distribution.rs::entry_canonical 完全一致 */
export function catalogEntryCanonical(e) {
  const roles = [...e.roles].sort().join(",");
  return `${e.skill_id}|${e.version}|${e.digest}|${roles}`;
}
