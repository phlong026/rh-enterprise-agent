import { sha256Hex, signEd25519Hex, catalogEntryCanonical, policyCanonical } from "./crypto.mjs";

export class ContractError extends Error {
  constructor(status, message) { super(message); this.status = status; }
}
export function check(condition,status,message) {
  if (!condition) throw new ContractError(status,message);
}

export function identifier(value) {
  check(typeof value === "string" && /^[a-zA-Z0-9_-]{1,100}$/.test(value),400,"请输入有效的标识符");
  return value;
}

export function record(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

const roles = new Map([
  ["工程",{tools:["list_local_files","read_template_summary","inspect_table_header"],skills:["s-weekly","s-minutes"]}],
  ["财务",{tools:["inspect_table_header"],skills:["s-recon"]}],
]);

export function defaults(role) {
  const assignment=roles.get(role);
  check(assignment,400,"请选择工程或财务岗位");
  return {
    allowed_tools:[...assignment.tools,"validate_office_result"],
    allowed_skills:assignment.skills,
    mandatory_skills:[],
    allowed_models:["intranet-qwen","local-llama"],
    offline_minutes:30,
  };
}

export function baseline(role, mode) {
  const config=defaults(role);
  config.allowed_tools.push("plan_office","project_library","project_memory","task_status","recent_drafts");
  if (mode === "demo") config.allowed_models.push("cloud-approved");
  return config;
}

export function restrictRole(role, config, mode) {
  check(record(config),400,"缺少岗位策略");
  const result=baseline(role, mode);
  for (const key of ["allowed_tools","allowed_skills","allowed_models"]) {
    const items=config[key];
    check(Array.isArray(items)&&items.every(item=>result[key].includes(item)),400,"岗位范围超出基准许可");
    result[key]=[...new Set(items)].sort();
  }
  // 旧岗位记录没有此字段。强制状态只能约束已获准的企业技能，不能授予新权限。
  const mandatory=Object.hasOwn(config,"mandatory_skills")?config.mandatory_skills:[];
  check(Array.isArray(mandatory)&&new Set(mandatory).size===mandatory.length&&
    mandatory.every(id=>result.allowed_skills.includes(id)),400,"请从本岗位已授权的技能中选择不重复的强制项");
  check(mode==="trial"||mandatory.length===0,403,"仅持久试用服务可签发强制技能");
  result.mandatory_skills=[...mandatory].sort();
  const n=config.offline_minutes;
  check(Number.isInteger(n)&&n>=0&&n<=30,400,"离线租期应为 0 至 30 分钟");
  result.offline_minutes=n;
  return result;
}

export function signedPolicy(session, keypair, now) {
  const {role,seq,config}=session;
  // 签名字段和旧包格式保持不变。暂停、换岗或隔离设备只签本次有效的强制项。
  const {mandatory_skills=[],...scope}=config;
  const mandatory=mandatory_skills.filter(id=>config.allowed_skills.includes(id)).sort();
  const bound=sha256Hex(JSON.stringify([session.tenant_id,session.subject,session.device_id,scope])).slice(0,16);
  const version=mandatory.length?"trial-2-":"trial-1-";
  const suffix=mandatory.length?"-required:"+mandatory.join(","):"";
  const policy={
    policy_version:version+role+"-r"+seq+"-"+bound+suffix,role,
    allowed_tools:config.allowed_tools, allowed_skills:config.allowed_skills,
    valid_until:Math.min(session.expires_at,now+1_800_000),revocation_seq:seq,
    offline_lease_until:Math.min(session.expires_at,now+60_000*config.offline_minutes),
  };
  policy.signature=signEd25519Hex(keypair.privateKey,"rh-policy-v1|"+policyCanonical(policy));
  return policy;
}

// 身份、策略与时间全部来自已验证会话或企业台账，调用者不能自行指定。
export function requireMediaRequest(mode, url, body) {
  check(mode === "trial", 403, "演示环境不签发离线授权或撤权介质");
  check(!url.search && Object.keys(body).length === 0, 400, "请提交空 JSON 对象，不附加参数");
}

export function signedOffline(session, keypair, issued_at) {
  const {tenant_id, subject, device_id} = session;
  check(session.expires_at > issued_at, 401, "请重新配对登录");
  check(session.config.offline_minutes > 0, 403, "该岗位未开放离线授权");
  const policy = signedPolicy(session, keypair, issued_at);
  const canonical = ["rh-offline-v1",tenant_id,subject,device_id,issued_at,policy.signature].join("|");
  return {tenant_id, subject, device_id, issued_at, policy,
    signature:signEd25519Hex(keypair.privateKey,canonical)};
}

export function signedRevocation(tenant_id, revocation_seq, keypair, issued_at) {
  const expires_at = issued_at + 1_800_000;
  const canonical = ["rh-revocation-v1",tenant_id,revocation_seq,issued_at,expires_at].join("|");
  return {tenant_id, revocation_seq, issued_at, expires_at,
    signature:signEd25519Hex(keypair.privateKey,canonical)};
}

export function signedModelPolicy({ role, seq, config }, keypair) {
  const allowed_models = [...config.allowed_models].sort();
  const canonical = ["rh-model-policy-v1", role, seq, allowed_models.join(",")].join("|");
  return { allowed_models, role, revocation_seq:seq,
    signature:signEd25519Hex(keypair.privateKey, canonical) };
}

// 按原始十进制解析基点，禁止在转成浮点后静默舍入多余小数。
function basisPoints(text) {
  check(/^(?:0|[1-9][0-9]{0,2})(?:\.[0-9]{1,2})?$/.test(text), 400, "进度最多允许两位小数");
  const [whole, fraction=""] = text.split(".");
  const n = Number(whole) * 100 + Number(fraction.padEnd(2, "0"));
  check(n <= 10_000, 400, "进度应为 0 至 100");
  return n;
}

export function validatePercentageSource(key, value, context) {
  if (typeof value === "number" && ["actual_pct","plan_pct","planned_pct"].includes(key)) {
    basisPoints(context.source);
  }
  return value;
}

function progressPoints(value) {
  check(typeof value === "number", 400, "进度必须为数字");
  return basisPoints(String(value));
}

// 单文件企业包为固定只读资源，不提供接收个人文件的上传接口。
const definitions = [
  ["s-weekly","工程周报","weekly","工程"],
  ["s-recon","收款核对","recon","财务"],
  ["s-minutes","会议纪要","minutes","工程"],
];
export function skillPackages(keypair) {
  const packs=[];
  for (const [skill_id,name,kind,role] of definitions) {
    for (const version of ["2.0.0","1.0.0"]) {
      const bytes=Buffer.from(["---","name: "+name,"version: "+version,"kind: "+kind,
        "title: "+name,"note: 请复核数据和原始依据","license: 企业内部使用","source: enterprise",
        "id: "+skill_id,"---","仅使用本次获准读取的文件，草稿须人工核对。",""].join("\n"));
      const digest=sha256Hex(bytes);
      const entry={skill_id,version,digest:"sha256:"+digest,roles:[role]};
      entry.signature=signEd25519Hex(keypair.privateKey,"rh-dist-catalog-v1|"+catalogEntryCanonical(entry));
      const pack_digest="sha256:"+sha256Hex("SKILL.md\u0001"+digest+"\u0002");
      packs.push({entry,package_base64:bytes.toString("base64"),pack_digest,
        pack_signature:signEd25519Hex(keypair.privateKey,"rh-enterprise-skill-v1|"+pack_digest)});
    }
  }
  return packs;
}

export function activePackages(packs, rows, mode, targets, deviceId) {
  return packs.filter(({entry})=>{
    if(mode==="demo"&&entry.skill_id==="s-minutes")return false;
    const selected=rows.find(r=>r.skill_id===entry.skill_id);
    if (selected?.paused) return false;
    const target=targets.find(t=>t.skill_id===entry.skill_id&&t.device_id===deviceId) ??
      targets.find(t=>t.skill_id===entry.skill_id&&t.device_id==="");
    return entry.version===(target?.version ?? selected?.version ?? "2.0.0");
  });
}

export function signedIsolatedKit(session,keypair,issuedAt,challenge,skills) {
  check(typeof challenge==="string"&&/^[0-9a-f]{64}$/.test(challenge),400,"请填写设备生成的 64 位小写十六进制挑战码");
  check(Array.isArray(skills)&&skills.length>=1&&skills.length<=3&&new Set(skills).size===skills.length&&
    skills.every(id=>definitions.some(([skillId])=>id===skillId)),400,"请明确选择 1 至 3 个不重复的企业技能");
  const allowed_skills=[...skills].sort();
  const packages=allowed_skills.map(id=>{
    const pack=session.allowed.find(p=>p.entry.skill_id===id);
    check(pack,403,"所选技能已暂停或不在此岗位授权范围内");
    return pack;
  });
  const {offline_minutes}=session.config;
  check(offline_minutes>0,403,"该岗位未开放离线授权");
  const allowed_tools=["inspect_table_header","validate_office_result"].filter(tool=>session.config.allowed_tools.includes(tool));
  check(allowed_tools.includes("validate_office_result") &&
    (allowed_skills.every(id=>id==="s-minutes")||allowed_tools.includes("inspect_table_header")),
    403,"岗位缺少所选技能需要的表头检查或成果复核工具");
  const grant=signedOffline({...session,expires_at:issuedAt+offline_minutes*60_000,
    config:{allowed_skills,allowed_tools,offline_minutes,mandatory_skills:session.config.mandatory_skills}},keypair,issuedAt);
  const revocation=signedRevocation(session.tenant_id,session.seq,keypair,issuedAt);
  const edition="air_gapped",mode="rules_only";
  const bound=packages.map(pack=>pack.entry.signature+":"+pack.pack_signature).join(",");
  const canonical=["rh-isolated-kit-v1",edition,mode,challenge,grant.signature,revocation.signature,bound].join("|");
  const kit={edition,mode,challenge,grant,revocation,packages,signature:signEd25519Hex(keypair.privateKey,canonical)};
  check(Buffer.byteLength(JSON.stringify(kit))<=96*1024,413,"离线介质过大，请减少技能数量");
  return kit;
}

export async function validateInference(body, session, mode) {
  const request_id=identifier(body.request_id);
  const model=body.model;
  check(typeof body.confidential==="boolean",400,"请明确保密标志");
  const confidential=body.confidential;
  check(session.config.allowed_models.includes(model),403,"模型未获批准");
  check(model!=="cloud-approved" || (mode==="demo"&&!confidential),403,"仅非保密演示支持模拟公网模型");
  const raw=body.summary_fields;
  check(record(raw),400,"缺少批准的数字汇总");
  const summary={};
  const number=(value,min,max)=>{
    check(Number.isSafeInteger(value)&&value>=min&&value<=max,400,"汇总值的类型或范围不符合要求");
    return value;
  };
  let skill;
  const progress=raw.plan_pct!==undefined||raw.planned_pct!==undefined||raw.actual_pct!==undefined;
  const finance=raw.diff_cents!==undefined||raw.diff_yuan!==undefined;
  const minutes=raw.action_count!==undefined;
  check(Number(progress)+Number(finance)+Number(minutes)===1,400,"请仅提供一类获准汇总");
  if (progress) {
    check(!(raw.plan_pct!==undefined&&raw.planned_pct!==undefined),400,"计划值重复");
    const plan=progressPoints(raw.plan_pct!==undefined?raw.plan_pct:raw.planned_pct);
    const actual=progressPoints(raw.actual_pct);
    summary.plan_pct=plan/100;
    summary.actual_pct=actual/100;
    if(raw.status!==undefined){
      const expected=actual===plan?"on_track":actual<plan?"behind":"ahead";
      check(raw.status===expected,400,"状态枚举与进度不符");
      summary.status=expected;
    }
    skill="s-weekly";
  } else if (finance) {
    check(!(raw.diff_cents!==undefined&&raw.diff_yuan!==undefined),400,"金额字段重复");
    summary.diff_cents=raw.diff_cents===undefined
      ? number(raw.diff_yuan,-1_000_000_000,1_000_000_000)*100
      : number(raw.diff_cents,-100_000_000_000,100_000_000_000);
    skill="s-recon";
  } else {
    summary.action_count=number(raw.action_count,0,10000);
    skill="s-minutes";
  }
  check(session.config.allowed_skills.includes(skill),403,"该岗位无权处理此类汇总");
  const payload_digest=sha256Hex(JSON.stringify({model,confidential,summary}));
  return {request_id,model,confidential,summary,skill,payload_digest};
}
