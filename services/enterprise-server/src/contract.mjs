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
    allowed_models:["intranet-qwen","local-llama"],
    offline_minutes:30,
  };
}

export function baseline(role) {
  const config=defaults(role);
  config.allowed_tools.push("plan_office");
  return config;
}

export function restrictRole(role, config) {
  check(record(config),400,"缺少岗位策略");
  const result=baseline(role);
  for (const key of ["allowed_tools","allowed_skills","allowed_models"]) {
    const items=config[key];
    check(Array.isArray(items)&&items.every(item=>result[key].includes(item)),400,"岗位范围超出基准许可");
    result[key]=[...new Set(items)].sort();
  }
  const n=config.offline_minutes;
  check(Number.isInteger(n)&&n>=0&&n<=30,400,"离线租期应为 0 至 30 分钟");
  result.offline_minutes=n;
  return result;
}

export function signedPolicy(session, keypair, now) {
  const {role,seq,config}=session;
  const bound = sha256Hex(JSON.stringify([session.tenant_id,session.subject,session.device_id,config])).slice(0,16);
  const policy={
    policy_version:"trial-1-"+role+"-r"+seq+"-"+bound,role,
    allowed_tools:config.allowed_tools, allowed_skills:config.allowed_skills,
    valid_until:Math.min(session.expires_at,now+1_800_000),revocation_seq:seq,
    offline_lease_until:Math.min(session.expires_at,now+60_000*config.offline_minutes),
  };
  policy.signature=signEd25519Hex(keypair.privateKey,"rh-policy-v1|"+policyCanonical(policy));
  return policy;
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

export function activePackages(packs, rows, mode) {
  return packs.filter(({entry})=>{
    if(mode==="demo"&&entry.skill_id==="s-minutes")return false;
    const selected=rows.find(r=>r.skill_id===entry.skill_id);
    return !selected ? entry.version==="2.0.0" : !selected.paused&&selected.version===entry.version;
  });
}

export async function validateInference(body, session, mode) {
  const request_id=identifier(body.request_id);
  const model=body.model;
  check(typeof body.confidential==="boolean",400,"请明确保密标志");
  const confidential=body.confidential;
  const demoCloud=mode==="demo"&&model==="cloud-approved";
  check(session.config.allowed_models.includes(model)||demoCloud,403,"模型未获批准");
  check(!(demoCloud&&confidential),403,"保密任务禁止回退公网");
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
    summary.plan_pct=number(raw.plan_pct!==undefined?raw.plan_pct:raw.planned_pct,0,100);
    summary.actual_pct=number(raw.actual_pct,0,100);
    if(raw.status!==undefined){
      const expected=summary.actual_pct===summary.plan_pct?"on_track":summary.actual_pct<summary.plan_pct?"behind":"ahead";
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
