-- 历史设计草案，保留供对照。试用服务使用 trial-v1.sql 与 trial-v2.sql，请勿合并安装。
-- 荣赫企业 Agent 内网企业服务 PostgreSQL 16 建表脚本（T31–T36）
-- 单企业独立库/实例部署；撤销序列与结算流水独立保存以便恢复核对（AC36B）。

CREATE TABLE IF NOT EXISTS tenants (
  tenant_id TEXT PRIMARY KEY,
  budget_remaining_cents BIGINT NOT NULL DEFAULT 0,
  allowed_models JSONB NOT NULL DEFAULT '[]'::jsonb,
  private_models JSONB NOT NULL DEFAULT '[]'::jsonb,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS users (
  tenant_id TEXT NOT NULL REFERENCES tenants(tenant_id),
  subject TEXT NOT NULL,
  role TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('active', 'disabled', 'expired')),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY (tenant_id, subject)
);

CREATE TABLE IF NOT EXISTS devices (
  tenant_id TEXT NOT NULL,
  device_id TEXT NOT NULL,
  subject TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('active', 'disabled')),
  bound_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY (tenant_id, device_id),
  FOREIGN KEY (tenant_id, subject) REFERENCES users(tenant_id, subject)
);

CREATE TABLE IF NOT EXISTS role_policies (
  policy_version TEXT PRIMARY KEY,
  role TEXT NOT NULL,
  allowed_tools JSONB NOT NULL,
  allowed_skills JSONB NOT NULL,
  valid_until TIMESTAMPTZ NOT NULL,
  revocation_seq BIGINT NOT NULL,
  offline_lease_until TIMESTAMPTZ NOT NULL,
  signature_hex TEXT NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS revocation_journal (
  revocation_seq BIGSERIAL PRIMARY KEY,
  tenant_id TEXT NOT NULL,
  subject TEXT,
  device_id TEXT,
  reason TEXT NOT NULL,
  operator TEXT NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS skill_catalog (
  skill_id TEXT NOT NULL,
  version TEXT NOT NULL,
  sha256_digest TEXT NOT NULL,
  roles JSONB NOT NULL,
  signature_hex TEXT NOT NULL,
  paused BOOLEAN NOT NULL DEFAULT false,
  published_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY (skill_id, version)
);

CREATE TABLE IF NOT EXISTS budget_ledger (
  request_id TEXT PRIMARY KEY,
  tenant_id TEXT NOT NULL REFERENCES tenants(tenant_id),
  subject TEXT NOT NULL,
  model TEXT NOT NULL,
  payload_digest TEXT NOT NULL,
  cost_cents BIGINT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('reserved', 'settled', 'needs_review', 'refunded')),
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS audit_logs (
  id BIGSERIAL PRIMARY KEY,
  ts TIMESTAMPTZ NOT NULL DEFAULT now(),
  event TEXT NOT NULL,
  redacted_detail JSONB NOT NULL
);
