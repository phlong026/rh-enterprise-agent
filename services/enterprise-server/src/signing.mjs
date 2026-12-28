import { createPrivateKey, createPublicKey } from "node:crypto";
import { generateEd25519Keypair } from "./crypto.mjs";

// 启动错误仅返回固定说明。绝不打印环境值、PEM 或底层 OpenSSL 错误。
export class SigningError extends Error {}

function requireSigning(condition, message) {
  if (!condition) throw new SigningError(message);
}

function identity(privateKey) {
  requireSigning(privateKey?.type === "private" && privateKey.asymmetricKeyType === "ed25519",
    "签名配置不匹配，请注入原实例的 Ed25519 私钥。");
  const publicKey = createPublicKey(privateKey);
  const publicKeyHex = publicKey.export({format:"der",type:"spki"}).subarray(-32).toString("hex");
  return { privateKey, publicKey, publicKeyHex };
}

function readKey(pem, passphrase) {
  try {
    return identity(createPrivateKey({ key:pem, format:"pem", passphrase }));
  } catch {
    throw new SigningError("企业签名私钥无法加载，请核对密钥类型、原签名口令和独立流水备份。");
  }
}

const mismatch = "企业签名公钥与原实例不一致。服务已停止，请恢复原签名配置和匹配的备份。";
const missing = "企业签名绑定缺失或损坏。请恢复原主库、独立流水及对应的签名配置。";

export function configureSigning({ mode, adminToken, signingPassphrase, signingPem, keypair, expectedPublicKey }) {
  const sources = [signingPassphrase, signingPem, keypair].filter(v => v !== undefined);
  if (mode === "demo") {
    requireSigning(!sources.length && expectedPublicKey === undefined, "演示模式不接受企业签名配置。");
    return async () => generateEd25519Keypair();
  }
  requireSigning(sources.length === 1,
    "请单独配置一种企业签名来源，RH_SIGNING_PASSPHRASE 或 RH_SIGNING_KEY_PEM。");
  if (expectedPublicKey !== undefined) {
    requireSigning(typeof expectedPublicKey === "string" && /^[a-f0-9]{64}$/.test(expectedPublicKey),
      "请核对 RH_SIGNING_EXPECTED_PUBLIC_KEY，企业签名公钥应为 64 位小写十六进制。");
  }
  let provided;
  if (signingPassphrase !== undefined) {
    requireSigning(typeof signingPassphrase === "string" && signingPassphrase !== adminToken &&
      /^[a-zA-Z0-9_+-]{32,256}$/.test(signingPassphrase),
      "企业签名口令须独立于管理员令牌，并使用 32 至 256 位随机值。");
  } else {
    provided = keypair !== undefined ? identity(keypair?.privateKey) : readKey(signingPem);
    requireSigning(!keypair || keypair.publicKeyHex === provided.publicKeyHex, mismatch);
    requireSigning(!expectedPublicKey || expectedPublicKey === provided.publicKeyHex, mismatch);
  }

  return async function loadSigning(tx, instance, revision) {
    const pin = await tx.one("SELECT instance,public_key FROM rh_signer_pin WHERE id=1");
    const row = await tx.one("SELECT * FROM journal.rh_signer WHERE id=1");
    const initial = revision === 0;
    const legacy = revision === 1;

    if (initial || legacy) {
      requireSigning(!pin && !row, mismatch);
      // 旧版本并未绑定公钥。只有管理员同时提供已核对的原公钥和原私钥才可升级。
      requireSigning(!legacy || (provided && expectedPublicKey),
        "旧库未记录签名身份。请同时注入原 Ed25519 私钥及独立核对的 RH_SIGNING_EXPECTED_PUBLIC_KEY 再升级。");
      requireSigning(!expectedPublicKey || provided, mismatch);
      const pair = provided ?? generateEd25519Keypair();
      const encrypted = provided ? null : pair.privateKey.export({
        format:"pem", type:"pkcs8", cipher:"aes-256-cbc", passphrase:signingPassphrase,
      });
      await tx.run("INSERT INTO rh_signer_pin VALUES (1,?,?)", instance, pair.publicKeyHex);
      await tx.run("INSERT INTO journal.rh_signer VALUES (1,?,?,?)", instance, pair.publicKeyHex, encrypted);
      if (legacy) await tx.run("UPDATE rh_profile SET revision=2 WHERE id=1");
      return pair;
    }
    requireSigning(pin && row, missing);
    requireSigning(pin.instance === instance && row.instance === instance && pin.public_key === row.public_key &&
      (!expectedPublicKey || row.public_key === expectedPublicKey), mismatch);
    requireSigning(provided ? row.encrypted_key === null :
      typeof row.encrypted_key === "string" && row.encrypted_key.startsWith("-----BEGIN ENCRYPTED PRIVATE KEY-----"),
      "企业签名来源已改变或加密私钥缺失。请恢复初次启动的签名方式和独立流水。");
    const pair = provided ?? readKey(row.encrypted_key, signingPassphrase);
    requireSigning(pair.publicKeyHex === pin.public_key, mismatch);
    return pair;
  };
}
