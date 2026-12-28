//! 组织、身份与设备（R31 / T31 / AC31A、AC31B）。
//!
//! 单企业实例：每实例独立租户，员工身份映射（受控）与短期凭证；
//! 受管设备绑定到员工，可停用；管理员与员工数据隔离（管理员不可读员工正文）。
//! 停用后的账号再次联网请求即拒绝，敏感动作同样阻断。

use serde::Serialize;

use crate::task_state::stable_digest64;

/// 员工身份（租户内）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Identity {
    /// 主体标识：`<tenant>/<name>`（同名员工在不同实例互不相通）
    pub subject: String,
    pub display_name: String,
    pub role: String,
    pub tenant_id: String,
    pub disabled: bool,
    /// 是否管理员（管理员仅管理，不读员工正文）
    pub is_admin: bool,
}

/// 受管设备（绑定到员工）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Device {
    pub device_id: String,
    pub tenant_id: String,
    pub bound_subject: String,
    pub enabled: bool,
}

/// 短期凭证（绑定实例、主体、设备与到期时间）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShortLivedToken {
    pub token: String,
    pub tenant_id: String,
    pub subject: String,
    pub device_id: String,
    pub expires_at: u64,
}

/// 单企业实例（隔离租户）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TenantInstance {
    pub tenant_id: String,
    pub identities: Vec<Identity>,
    pub devices: Vec<Device>,
    /// 员工业务数据（正文/任务摘要）：按主体存储，管理员不可读
    employee_data: Vec<(String, String)>,
}

impl TenantInstance {
    pub fn new(tenant_id: &str) -> Self {
        Self {
            tenant_id: tenant_id.to_string(),
            identities: Vec::new(),
            devices: Vec::new(),
            employee_data: Vec::new(),
        }
    }

    /// 建立员工身份（受控身份映射：由企业名册映射到本实例主体）。
    /// 返回主体标识；同实例同名员工不重复建立。
    pub fn create_identity(&mut self, display_name: &str, role: &str) -> String {
        let subject = format!("{}/{}", self.tenant_id, display_name);
        if !self.identities.iter().any(|i| i.subject == subject) {
            self.identities.push(Identity {
                subject: subject.clone(),
                display_name: display_name.to_string(),
                role: role.to_string(),
                tenant_id: self.tenant_id.clone(),
                disabled: false,
                is_admin: false,
            });
        }
        subject
    }

    /// 建立管理员（隔离管理员：仅管理元数据，不读员工正文）。
    pub fn create_admin(&mut self, display_name: &str) -> String {
        let subject = format!("{}/{}", self.tenant_id, display_name);
        if !self.identities.iter().any(|i| i.subject == subject) {
            self.identities.push(Identity {
                subject: subject.clone(),
                display_name: display_name.to_string(),
                role: "admin".to_string(),
                tenant_id: self.tenant_id.clone(),
                disabled: false,
                is_admin: true,
            });
        }
        subject
    }

    /// 绑定受管设备到员工。
    pub fn bind_device(&mut self, subject: &str, device_id: &str) -> Result<(), String> {
        if !self.identities.iter().any(|i| i.subject == subject) {
            return Err(format!("主体不存在: {subject}"));
        }
        if !self.devices.iter().any(|d| d.device_id == device_id) {
            self.devices.push(Device {
                device_id: device_id.to_string(),
                tenant_id: self.tenant_id.clone(),
                bound_subject: subject.to_string(),
                enabled: true,
            });
        }
        Ok(())
    }

    /// 停用设备。
    pub fn disable_device(&mut self, device_id: &str) -> Result<(), String> {
        let dev = self
            .devices
            .iter_mut()
            .find(|d| d.device_id == device_id)
            .ok_or_else(|| format!("设备不存在: {device_id}"))?;
        dev.enabled = false;
        Ok(())
    }

    /// 停用账号。
    pub fn disable_identity(&mut self, subject: &str) -> Result<(), String> {
        let id = self
            .identities
            .iter_mut()
            .find(|i| i.subject == subject)
            .ok_or_else(|| format!("主体不存在: {subject}"))?;
        id.disabled = true;
        Ok(())
    }

    /// 某员工的受管设备列表（只含本实例；按设备号排序保证一致）。
    pub fn list_devices(&self, subject: &str) -> Vec<String> {
        let mut out: Vec<String> = self
            .devices
            .iter()
            .filter(|d| d.bound_subject == subject)
            .map(|d| d.device_id.clone())
            .collect();
        out.sort();
        out
    }

    /// 写入员工业务数据（非管理员），仅本人可读。
    pub fn put_employee_data(&mut self, subject: &str, content: &str) {
        self.employee_data
            .push((subject.to_string(), content.to_string()));
    }

    /// 员工读取自己的数据（仅本人）。
    pub fn read_employee_data(&self, subject: &str) -> Vec<String> {
        self.employee_data
            .iter()
            .filter(|(s, _)| s == subject)
            .map(|(_, c)| c.clone())
            .collect()
    }
}

/// 签发短期凭证（受控身份映射后由企业实例签发）。
pub fn issue_token(
    instance: &TenantInstance,
    subject: &str,
    device_id: &str,
    now: u64,
    ttl_ms: u64,
) -> Result<ShortLivedToken, String> {
    let identity = instance
        .identities
        .iter()
        .find(|i| i.subject == subject)
        .ok_or_else(|| format!("主体不存在: {subject}"))?;
    if identity.disabled {
        return Err("账号已停用，拒绝签发凭证".into());
    }
    let device = instance
        .devices
        .iter()
        .find(|d| d.device_id == device_id && d.bound_subject == subject)
        .ok_or_else(|| format!("设备未绑定到该员工: {device_id}"))?;
    if !device.enabled {
        return Err("设备已停用，拒绝签发凭证".into());
    }
    let digest = stable_digest64(
        format!("{}|{}|{}|{}", instance.tenant_id, subject, device_id, now).as_bytes(),
    );
    Ok(ShortLivedToken {
        token: format!("tok-{digest:016x}"),
        tenant_id: instance.tenant_id.clone(),
        subject: subject.to_string(),
        device_id: device_id.to_string(),
        expires_at: now + ttl_ms,
    })
}

/// 校验凭证（每次联网请求时调用）：租户、身份、设备、到期全部复核。
/// 账号被停用后，已签发的凭证立即失效（AC31B）。
pub fn validate_token(
    instance: &TenantInstance,
    token: &ShortLivedToken,
    now: u64,
) -> Result<(), String> {
    if token.tenant_id != instance.tenant_id {
        return Err("凭证租户与实例不符（跨实例拒绝）".into());
    }
    if now > token.expires_at {
        return Err("短期凭证已过期".into());
    }
    let identity = instance
        .identities
        .iter()
        .find(|i| i.subject == token.subject)
        .ok_or_else(|| "身份不存在".to_string())?;
    if identity.disabled {
        return Err("账号已停用，拒绝本次请求".into());
    }
    let device = instance
        .devices
        .iter()
        .find(|d| d.device_id == token.device_id && d.bound_subject == token.subject)
        .ok_or_else(|| "设备未绑定到该员工".to_string())?;
    if !device.enabled {
        return Err("设备已停用，拒绝本次请求".into());
    }
    Ok(())
}

/// 员工敏感动作前复核（如提交/定稿/导出）：停用或设备停用均拒绝。
pub fn sensitive_action(
    instance: &TenantInstance,
    token: &ShortLivedToken,
    now: u64,
) -> Result<(), String> {
    validate_token(instance, token, now)
}

/// 管理员列举身份元数据（仅元数据：主体/显示名/角色/停用状态，不含员工正文）。
pub fn admin_list_identities(
    instance: &TenantInstance,
    admin_subject: &str,
) -> Result<Vec<(String, String, String, bool)>, String> {
    let admin = instance
        .identities
        .iter()
        .find(|i| i.subject == admin_subject)
        .ok_or_else(|| "管理员不存在".to_string())?;
    if !admin.is_admin {
        return Err("普通用户无权访问管理接口".into());
    }
    Ok(instance
        .identities
        .iter()
        .map(|i| (i.subject.clone(), i.display_name.clone(), i.role.clone(), i.disabled))
        .collect())
}

/// 管理员尝试读取员工正文：一律拒绝（隔离管理员）。
pub fn admin_read_employee_content(
    instance: &TenantInstance,
    admin_subject: &str,
    target_subject: &str,
) -> Result<Vec<String>, String> {
    let admin = instance
        .identities
        .iter()
        .find(|i| i.subject == admin_subject)
        .ok_or_else(|| "管理员不存在".to_string())?;
    if !admin.is_admin {
        return Err("普通用户无权访问".into());
    }
    if target_subject != admin_subject {
        return Err("管理员不得读取员工正文（仅可管理元数据）".into());
    }
    Ok(instance.read_employee_data(target_subject))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ac31a_两个实例同名员工仅访问各自数据且设备列表一致() {
        // 实例 A
        let mut inst_a = TenantInstance::new("tenant-a");
        let a_zhang = inst_a.create_identity("张伟", "engineer");
        inst_a.bind_device(&a_zhang, "dev-a-1").unwrap();
        inst_a.put_employee_data(&a_zhang, "A 实例的员工正文");

        // 实例 B：同名员工
        let mut inst_b = TenantInstance::new("tenant-b");
        let b_zhang = inst_b.create_identity("张伟", "engineer");
        inst_b.bind_device(&b_zhang, "dev-b-1").unwrap();
        inst_b.put_employee_data(&b_zhang, "B 实例的员工正文");

        // 主体标识带租户前缀，同名不同人
        assert_eq!(a_zhang, "tenant-a/张伟");
        assert_eq!(b_zhang, "tenant-b/张伟");
        assert_ne!(a_zhang, b_zhang);

        // 各自只访问自己的数据
        assert_eq!(inst_a.read_employee_data(&a_zhang), vec!["A 实例的员工正文".to_string()]);
        assert_eq!(inst_b.read_employee_data(&b_zhang), vec!["B 实例的员工正文".to_string()]);
        assert!(inst_a.read_employee_data(&b_zhang).is_empty(), "跨实例主体在 A 无数据");
        assert!(inst_b.read_employee_data(&a_zhang).is_empty());

        // 设备列表一致（各自实例内稳定且不含对方设备）
        let list_a1 = inst_a.list_devices(&a_zhang);
        let list_a2 = inst_a.list_devices(&a_zhang);
        assert_eq!(list_a1, vec!["dev-a-1".to_string()]);
        assert_eq!(list_a1, list_a2, "重复查询一致");
        assert_eq!(inst_b.list_devices(&b_zhang), vec!["dev-b-1".to_string()]);

        // A 实例签发的凭证不能用于 B 实例
        let tok_a = issue_token(&inst_a, &a_zhang, "dev-a-1", 1_000, 60_000).unwrap();
        assert!(validate_token(&inst_b, &tok_a, 2_000).is_err(), "跨实例凭证拒绝");
        validate_token(&inst_a, &tok_a, 2_000).unwrap();
    }

    #[test]
    fn ac31b_停用已登录账号后再次联网请求被拒绝且敏感动作阻断() {
        let mut inst = TenantInstance::new("tenant-a");
        let zhang = inst.create_identity("张伟", "engineer");
        inst.bind_device(&zhang, "dev-a-1").unwrap();
        let token = issue_token(&inst, &zhang, "dev-a-1", 1_000, 60_000).unwrap();

        // 停用前：正常
        validate_token(&inst, &token, 2_000).unwrap();
        sensitive_action(&inst, &token, 2_000).unwrap();

        // 停用账号
        inst.disable_identity(&zhang).unwrap();

        // 已签发凭证再次联网请求 → 拒绝
        let err = validate_token(&inst, &token, 3_000).unwrap_err();
        assert!(err.contains("账号已停用"), "实际: {err}");
        // 敏感动作被阻断
        let err2 = sensitive_action(&inst, &token, 3_000).unwrap_err();
        assert!(err2.contains("账号已停用"), "实际: {err2}");
        // 重新签发也被拒
        assert!(issue_token(&inst, &zhang, "dev-a-1", 4_000, 60_000).is_err());

        // 设备停用同样阻断
        let mut inst2 = TenantInstance::new("tenant-b");
        let li = inst2.create_identity("李娜", "finance");
        inst2.bind_device(&li, "dev-b-2").unwrap();
        let tok2 = issue_token(&inst2, &li, "dev-b-2", 1_000, 60_000).unwrap();
        inst2.disable_device("dev-b-2").unwrap();
        assert!(validate_token(&inst2, &tok2, 2_000).is_err());
    }

    #[test]
    fn 隔离管理员_可管元数据但不可读员工正文() {
        let mut inst = TenantInstance::new("tenant-a");
        let zhang = inst.create_identity("张伟", "engineer");
        let admin = inst.create_admin("管理员");
        inst.bind_device(&zhang, "dev-a-1").unwrap();
        inst.put_employee_data(&zhang, "员工正文内容");

        // 管理员列举身份元数据：成功
        let list = admin_list_identities(&inst, &admin).unwrap();
        assert!(list.iter().any(|(s, ..)| s == &zhang));

        // 管理员读员工正文：拒绝
        let err = admin_read_employee_content(&inst, &admin, &zhang).unwrap_err();
        assert!(err.contains("不得读取员工正文"), "实际: {err}");

        // 普通员工不能访问管理接口
        assert!(admin_list_identities(&inst, &zhang).is_err());
    }
}
