-- 试用服务版本 3。空设备号表示员工范围，非空设备号只对该员工的已批准设备生效。
CREATE TABLE rh_skill_targets (
  subject TEXT NOT NULL REFERENCES rh_users(subject),
  device_id TEXT NOT NULL,
  skill_id TEXT NOT NULL,
  version TEXT NOT NULL,
  PRIMARY KEY (subject, device_id, skill_id)
);
