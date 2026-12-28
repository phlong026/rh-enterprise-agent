//! 未受理凭证沿用配对时固定的企业公钥。不能用 HTTP 状态、错误文案或查无记录代替。
use super::{Identity, Path, Value, session_for};
use crate::trial::model::approved_digest;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decline {
    request_id: String,
    model: String,
    payload_digest: String,
    reason: String,
    status: String,
    cost_cents: u64,
    reserved_cents: u64,
    upstream_calls: u64,
    signature: String,
}

fn verify(
    key: &str,
    who: &Identity,
    id: &str,
    model: &str,
    fields: &Value,
    response: &Value,
) -> Option<&'static str> {
    let row: Decline = serde_json::from_value(response.clone()).ok()?;
    if row.status != "not_accepted"
        || row.request_id != id
        || row.model != model
        || row.cost_cents != 0
        || row.reserved_cents != 0
        || row.upstream_calls != 0
        || !super::valid_id(id)
        || !matches!(model, "intranet-qwen" | "local-llama")
        || approved_digest(model, fields)? != row.payload_digest
    {
        return None;
    }
    let reason = match row.reason.as_str() {
        "quota" => "试用额度不足",
        "frozen" => "新请求已冻结",
        "not_configured" => "企业尚未连接获准的本机模型",
        _ => return None,
    };
    let canonical = format!(
        "rh-model-not-accepted-v1|{}|{}|{}|{id}|{model}|{}|{}|0|0|0",
        who.tenant_id, who.subject, who.device_id, row.payload_digest, row.reason
    );
    crate::crypto::ed25519_verify_hex(key, canonical.as_bytes(), &row.signature).ok()?;
    Some(reason)
}

pub(crate) fn verified_decline(
    root: &Path,
    id: &str,
    model: &str,
    fields: &Value,
    response: &Value,
) -> Result<&'static str, String> {
    let s = session_for(root)?;
    verify(&s.key, &s.identity, id, model, fields, response)
        .ok_or_else(|| "未能核实企业未受理凭证，仍需按原请求号核对".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn signed_zero_decline_is_bound_to_the_original_actor_request_model_and_fields() {
        let (private, key) = crate::crypto::generate_ed25519_keypair();
        let who = Identity {
            tenant_id: "tenant".into(),
            subject: "staff".into(),
            device_id: "device".into(),
            role: "工程".into(),
            expires_at: 1,
            port: 8787,
            scope: "scope".into(),
            offline: false,
            isolated: None,
        };
        let fields = json!({"action_count":7});
        let model = "intranet-qwen";
        let digest = approved_digest(model, &fields).unwrap();
        let canonical = format!(
            "rh-model-not-accepted-v1|tenant|staff|device|request|{model}|{digest}|quota|0|0|0"
        );
        let row = json!({"request_id":"request","model":model,"payload_digest":digest,"reason":"quota",
            "cost_cents":0,"reserved_cents":0,"upstream_calls":0,"status":"not_accepted",
            "signature":crate::crypto::ed25519_sign_hex(&private,canonical.as_bytes())});
        let valid = |actor: &Identity, response: &Value| {
            verify(&key, actor, "request", model, &fields, response).is_some()
        };
        assert!(valid(&who, &row));
        for different in [
            Identity {
                tenant_id: "another".into(),
                ..who.clone()
            },
            Identity {
                subject: "other".into(),
                ..who.clone()
            },
            Identity {
                device_id: "old".into(),
                ..who.clone()
            },
        ] {
            assert!(!valid(&different, &row));
        }
        assert!(verify(&key, &who, "other", model, &fields, &row).is_none());
        assert!(verify(&key, &who, "request", "local-llama", &fields, &row).is_none());
        assert!(
            verify(
                &key,
                &who,
                "request",
                model,
                &json!({"action_count":6}),
                &row
            )
            .is_none()
        );
        for (field, bad) in [
            ("signature", json!("invalid")),
            ("upstream_calls", json!(1)),
            ("cost_cents", json!(1)),
            ("reserved_cents", json!(1)),
            ("reason", json!("frozen")),
            ("status", json!("needs_review")),
            ("request_id", json!("new")),
            ("result", json!({"output":"存在结果"})),
        ] {
            let mut other = row.clone();
            other[field] = bad;
            assert!(!valid(&who, &other), "{field}");
        }
    }
}
