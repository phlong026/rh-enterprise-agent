-- 试用服务版本 2。主库保留信任锚，独立流水保留同一实例的公钥和可选加密 PKCS#8。
CREATE TABLE IF NOT EXISTS rh_signer_pin (
  id INTEGER PRIMARY KEY CHECK(id=1),
  instance TEXT NOT NULL,
  public_key TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS journal.rh_signer (
  id INTEGER PRIMARY KEY CHECK(id=1),
  instance TEXT NOT NULL,
  public_key TEXT NOT NULL,
  encrypted_key TEXT
);
