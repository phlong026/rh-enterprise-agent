-- 独立的未受理记录。不预占、不结算，恢复旧主库时保留较新的独立流水。
CREATE TABLE IF NOT EXISTS journal.rh_declines (
  request_hash TEXT NOT NULL PRIMARY KEY CHECK(length(request_hash)=64),
  actor_hash TEXT NOT NULL CHECK(length(actor_hash)=64),
  model TEXT NOT NULL,
  payload_digest TEXT NOT NULL CHECK(length(payload_digest)=64),
  reason TEXT NOT NULL CHECK(reason IN ('frozen','not_configured','quota')),
  ts BIGINT NOT NULL
);
