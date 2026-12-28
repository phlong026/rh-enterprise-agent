-- 试用服务版本 1。由启动事务创建，journal 由应用预先附加或建 schema。

CREATE TABLE IF NOT EXISTS rh_profile (id INTEGER PRIMARY KEY CHECK(id=1), tenant TEXT NOT NULL, instance TEXT NOT NULL, seq BIGINT NOT NULL, revision INTEGER NOT NULL);

CREATE TABLE IF NOT EXISTS rh_users (subject TEXT PRIMARY KEY, department TEXT NOT NULL, role TEXT NOT NULL, active INTEGER NOT NULL);

CREATE TABLE IF NOT EXISTS rh_devices (device_id TEXT PRIMARY KEY, subject TEXT NOT NULL REFERENCES rh_users(subject), active INTEGER NOT NULL);

CREATE TABLE IF NOT EXISTS rh_catalog (skill_id TEXT PRIMARY KEY, version TEXT NOT NULL, paused INTEGER NOT NULL);

CREATE TABLE IF NOT EXISTS rh_roles (role TEXT PRIMARY KEY, config TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS journal.rh_register (id INTEGER PRIMARY KEY CHECK(id=1), tenant TEXT NOT NULL, instance TEXT NOT NULL, seq BIGINT NOT NULL, quota BIGINT NOT NULL, remaining BIGINT NOT NULL, online INTEGER NOT NULL);

CREATE TABLE IF NOT EXISTS journal.rh_changes (seq BIGINT PRIMARY KEY, kind TEXT NOT NULL, data TEXT NOT NULL, ts BIGINT NOT NULL);

CREATE TABLE IF NOT EXISTS journal.rh_ledger (request_id TEXT PRIMARY KEY, subject TEXT NOT NULL, model TEXT NOT NULL, payload_digest TEXT NOT NULL, status TEXT NOT NULL CHECK(status IN ('reserved','needs_review','settled')), reserve BIGINT NOT NULL, cost BIGINT, price_version TEXT NOT NULL, usage_data TEXT, evidence TEXT, ts BIGINT NOT NULL);

CREATE TABLE IF NOT EXISTS journal.rh_audit (id INTEGER PRIMARY KEY, ts BIGINT NOT NULL, event TEXT NOT NULL, ref TEXT NOT NULL);
