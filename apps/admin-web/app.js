// 管理员令牌仅在本页内存中使用，禁止重定向或发往其他地址。
export function buildAdminHeaders(token) {
  return { "content-type":"application/json", authorization:"Bearer " + token.trim() };
}

async function request(base, token, path, payload) {
  const url = new URL("/v1/admin/" + path, base);
  if (typeof window !== "undefined" && url.origin !== window.location.origin) throw Error("仅允许访问当前企业服务");
  const res = await fetch(url, {
    method:payload ? "POST" : "GET", headers:buildAdminHeaders(token),
    body:payload ? JSON.stringify(payload) : undefined, redirect:"error", cache:"no-store",
    credentials:"omit", signal:AbortSignal.timeout(12_000),
  });
  const data = await res.json();
  if (!res.ok) throw Error(data.error ?? "服务不可用，请刷新后核对操作记录");
  return data;
}

export const fetchOverview = (base,token,offset=0) => request(base,token,"overview?offset="+offset);
export const fetchAudit = (base,token,offset=0) => request(base,token,"audit?offset="+offset);
export const revokeTarget = (base,token,payload) => request(base,token,"revoke",payload);
export const setBudgetDbOnline = (base,token,online) => request(base,token,"budget-db-status",{online});

export const issueRevocationMedia = (base,token) => request(base,token,"revocation-media",{});

// 只交付当前企业的五个公开字段。验签由已配对桌面使用固定公钥完成。
export function mediaText(data,overview,now=Date.now()) {
  const fields=["expires_at","issued_at","revocation_seq","signature","tenant_id"];
  if (!data || Object.keys(data).sort().join(",")!==fields.join(",") ||
      !Number.isSafeInteger(data.issued_at) || !Number.isSafeInteger(data.expires_at) ||
      data.expires_at-data.issued_at!==1_800_000 || !Number.isSafeInteger(data.revocation_seq) ||
      typeof data.signature!=="string" || !/^[0-9a-f]{128}$/.test(data.signature)) {
    throw Error("撤权介质无效，请重新生成。");
  }
  if (overview.mode!=="trial" || data.tenant_id!==overview.tenants[0].tenant_id) throw Error("企业不匹配，请重新登录。");
  if (data.revocation_seq!==overview.revocation_seq) throw Error("策略已变化，请刷新数据后重新生成。");
  if (now<data.issued_at || now>=data.expires_at) throw Error("介质已过期或本机时间异常，请核对时间后重新生成。");
  return JSON.stringify(data);
}

// 即使服务返回意外结构，管理台也不得直接将它保存为文件。
export function diagnosticBlob(data) {
  const integer=n=>Number.isSafeInteger(n)&&n>=0;
  const stats=["schema_version","revocation_seq","users","devices","denied_requests"];
  const statuses=["reserved","needs_review","settled"];
  if(!exact(data,["format_version",...stats,"ledger"]) || data.format_version!==1 ||
    !stats.every(key=>integer(data[key])) || !exact(data.ledger,["frozen",...statuses]) ||
    typeof data.ledger.frozen!=="boolean" || !statuses.every(key=>integer(data.ledger[key]))) {
    throw Error("诊断字段或版本异常，未下载文件。");
  }
  return new Blob([JSON.stringify(data,null,2)+"\n"],{type:"application/json;charset=utf-8"});
}

export async function downloadDiagnostic(base,token,manual,save) {
  if(manual!==true)return;
  const data=await request(base,token,"diagnostics",{manual:true});
  save(diagnosticBlob(data),"ronghe-diagnostics-v1.json");
}

export function parseRegistration(text) {
  let entry;
  try {
    if(typeof text==="string"&&text.length<=4096)entry=JSON.parse(text.trim());
  } catch { throw Error("设备登记不是有效的 JSON，请重新复制。"); }
  const id=value=>typeof value==="string"&&/^[a-zA-Z0-9_-]{1,100}$/.test(value);
  if(!entry||Object.keys(entry).length!==4||!id(entry.tenant_id)||!id(entry.subject)||!id(entry.device_id)||
    typeof entry.challenge!=="string"||!/^[0-9a-f]{64}$/.test(entry.challenge)) {
    throw Error("设备登记须包含企业、成员、设备编号与 64 位小写十六进制挑战码。");
  }
  return entry;
}

// 试投只覆盖版本，不能扩张岗位权限或恢复暂停的技能。
function availableSkills(data,binding) {
  const {subject,role,device_id}=binding;
  const config=data.roles.find(item=>item.role===role).config;
  const targets=data.pilot_targets.filter(item=>item.subject===subject);
  return data.catalog.filter(item=>!item.paused&&item.roles.includes(role)&&config.allowed_skills.includes(item.skill_id))
    .map(item=>{
      const target=id=>targets.find(row=>row.device_id===id&&row.skill_id===item.skill_id);
      const device=target(device_id),member=target("");
      return {...item,version:device?.version??member?.version??item.version,
        mandatory:config.mandatory_skills?.includes(item.skill_id)??false,
        source:device?"设备试投":member?"成员试投":"企业版本"};
    });
}

export function registrationScope(text,data) {
  const registration=parseRegistration(text);
  if(data.mode!=="trial")throw Error("请使用持久试用服务。");
  if(registration.tenant_id!==data.tenants[0].tenant_id)throw Error("登记企业不匹配，请重新核对。");
  const binding=data.bindings.find(row=>row.subject===registration.subject&&row.device_id===registration.device_id);
  if(!binding)throw Error("本页未找到对应成员和设备。请先核对绑定，或切换到设备所在页后重新粘贴。");
  if(!binding.user_active||!binding.device_active)throw Error("成员或设备已经停用。");
  const {role}=binding;
  const {offline_minutes,allowed_tools}=data.roles.find(row=>row.role===role).config;
  if(!offline_minutes)throw Error("该岗位未开放离线授权。");
  const tools=["inspect_table_header","validate_office_result"].filter(id=>allowed_tools.includes(id));
  const skills=availableSkills(data,binding).filter(item=>tools.includes("validate_office_result")&&
    (item.skill_id==="s-minutes"||tools.includes("inspect_table_header")));
  if(!skills.length)throw Error("当前岗位没有工具权限齐全的可用技能，请先核对岗位设置和暂停状态。");
  return {registration,role,offline_minutes,tools,skills};
}

const exact=(item,keys)=>item&&typeof item==="object"&&!Array.isArray(item)&&
  Object.keys(item).length===keys.length&&keys.every(key=>Object.hasOwn(item,key));
const sameList=(actual,expected)=>Array.isArray(actual)&&actual.length===expected.length&&
  actual.every((value,index)=>value===expected[index]);
const signed=value=>typeof value==="string"&&/^[0-9a-f]{128}$/.test(value);
const digest=value=>typeof value==="string"&&/^sha256:[0-9a-f]{64}$/.test(value);

// 管理端只保存与当前选择一致的固定字段。离线端仍须独立核验受信公钥、每层签名与技能内容。
export function offlineBlob(kit,data,scope,ids) {
  const {registration,role,offline_minutes,tools,skills}=scope;
  const valid=ok=>{if(!ok)throw Error("介质与登记或当前策略不一致，请刷新后重新核对。");};
  valid(exact(kit,["edition","mode","challenge","grant","revocation","packages","signature"])&&
    kit.edition==="air_gapped"&&kit.mode==="rules_only"&&kit.challenge===registration.challenge&&signed(kit.signature));
  const {grant,revocation,packages}=kit;
  valid(exact(grant,["tenant_id","subject","device_id","issued_at","policy","signature"])&&signed(grant.signature)&&
    grant.tenant_id===registration.tenant_id&&grant.subject===registration.subject&&grant.device_id===registration.device_id);
  mediaText(revocation,data);
  const {policy,issued_at}=grant;
  const end=issued_at+offline_minutes*60_000;
  const locked=ids.filter(id=>skills.some(item=>item.skill_id===id&&item.mandatory));
  const prefix=(locked.length?"trial-2-":"trial-1-")+role+"-r"+data.revocation_seq+"-";
  const suffix=locked.length?"-required:"+locked.join(","):"";
  valid(issued_at===revocation.issued_at&&Date.now()<end&&end<=revocation.expires_at&&
    exact(policy,["policy_version","role","allowed_tools","allowed_skills","valid_until","revocation_seq","offline_lease_until","signature"])&&
    policy.role===role&&policy.revocation_seq===data.revocation_seq&&signed(policy.signature)&&
    policy.valid_until===end&&policy.offline_lease_until===end&&sameList(policy.allowed_tools,tools)&&
    sameList(policy.allowed_skills,ids)&&typeof policy.policy_version==="string"&&
    policy.policy_version.startsWith(prefix)&&/^[0-9a-f]{16}$/.test(policy.policy_version.slice(prefix.length,prefix.length+16))&&
    policy.policy_version.slice(prefix.length+16)===suffix);
  valid(Array.isArray(packages)&&packages.length===ids.length);
  for(const [index,pack] of packages.entries()) {
    const skill=skills.find(row=>row.skill_id===ids[index]);
    valid(skill&&exact(pack,["entry","package_base64","pack_digest","pack_signature"])&&signed(pack.pack_signature)&&
      digest(pack.pack_digest)&&typeof pack.package_base64==="string"&&/^[A-Za-z0-9+/]+={0,2}$/.test(pack.package_base64));
    const entry=pack.entry;
    valid(exact(entry,["skill_id","version","roles","digest","signature"])&&entry.skill_id===skill.skill_id&&
      entry.version===skill.version&&sameList(entry.roles,skill.roles)&&digest(entry.digest)&&signed(entry.signature));
  }
  const blob=new Blob([JSON.stringify(kit)],{type:"application/json;charset=utf-8"});
  valid(blob.size<=96*1024);
  return blob;
}

export async function downloadOfflineKit(base,token,data,text,skills,manual,save) {
  if(manual!==true)return;
  const scope=registrationScope(text,data);
  if(!Array.isArray(skills)||!skills.length||skills.length>3||new Set(skills).size!==skills.length||
    !skills.every(id=>scope.skills.some(item=>item.skill_id===id)))throw Error("请明确选择获准的技能。");
  const {subject,device_id,challenge}=scope.registration;
  const ids=[...skills].sort();
  const kit=await request(base,token,"offline-kit",{subject,device_id,challenge,skills:ids});
  save(offlineBlob(kit,data,scope,ids),"kit.json");
}

const names = {
  "s-weekly":"工程周报", "s-recon":"收款核对", "s-minutes":"会议纪要",
  list_local_files:"列出本地文件", read_template_summary:"读取模板摘要", inspect_table_header:"查看表头",
  validate_office_result:"本地复核成果", plan_office:"本机模型规划（可选）",
  project_library:"项目资料库", project_memory:"项目记忆",
  task_status:"任务状态统计（只读）", recent_drafts:"近期草稿计数（只读）",
  "local-llama":"本地模型（local-llama）", "intranet-qwen":"内网模型（intranet-qwen）",
  "cloud-approved":"模拟公网（仅非保密演示）",
};
const events = {
  "admin.pilot":"调整技能试投", "admin.offline_kit":"签发隔离介质",
  "admin.diagnostics":"生成脱敏诊断",
  "auth.offline":"设备转为离线授权", "admin.revocation_media":"签发撤权介质",
  "auth.issued":"设备已登录", "auth.logout":"设备已退出", "admin.member":"保存成员绑定",
  "admin.pair":"签发配对信息", "admin.revoke":"撤销授权", "admin.role":"调整岗位",
  "admin.catalog":"变更技能版本", "admin.freeze":"冻结新请求", "admin.unfreeze":"恢复新请求",
  "admin.resolve":"人工核对结算", "admin.quota":"调整试用额度", "request.denied":"拒绝请求",
  "skills.download":"下载技能", "gateway.reserved":"预占额度", "gateway.settled":"完成结算",
  "gateway.needs_review":"等待人工核对", "restore.replayed":"已恢复撤权流水",
};

if (typeof document !== "undefined") {
  const $ = id => document.getElementById(id);
  const base = window.location.origin;
  const elem = (tag,text,style) => {
    const node = document.createElement(tag);
    if (text != null) node.textContent = text;
    if (style) node.className = style;
    return node;
  };
  const message = (text,error=false) => {
    $("msg").className = error ? "notice error" : "notice";
    $("msg").textContent = text;
    $("msg").hidden = !text;
  };
  const shortTime = ts => new Date(ts).toLocaleString("zh-CN",{hour12:false});
  const format = value => value.toLocaleString("zh-CN");
  const modeName = data => data.mode === "trial" ? "持久试用 · "+data.storage : "内存演示 · 关停即清空";
  let token="",overview,memberOffset=0,auditOffset=0,clearTimer,sessionTimer;
  let panelVersion=0,media=null;
  function clearPanels() {
    panelVersion++;
    clearRegistration();
    clearTimeout(clearTimer);
    media=null;
    $("media-panel").hidden=true;
    $("media-json").value="";
    $("media-label").textContent="";
    $("pair-panel").hidden = true;
    $("pair-json").value = "";
    $("public-key").textContent = "";
    $("pair-label").textContent = "";
  }
  function forget() {
    clearPanels();
    clearTimeout(sessionTimer);
    token="";
    $("kit-public-key").textContent="";
    $("admin-token").value="";
    $("console").hidden=true;
  }
  function logout() { forget(); window.location.reload(); }
  window.addEventListener("pagehide",forget);
  window.addEventListener("pageshow",e=>{ if(e.persisted) logout(); });
  $("logout").onclick=logout;
  $("hide-pair").onclick=clearPanels;
  $("hide-media").onclick=clearPanels;
  $("copy-pair").onclick=async()=>{
    try {
      await navigator.clipboard.writeText($("pair-json").value);
      message("已复制本设备的一次性配对信息。");
    } catch {
      $("pair-json").select();
      message("未获剪贴板权限，已选中内容，请手动复制。",true);
    }
  };

  function act(button, handler) {
    return async event => {
      event?.preventDefault();
      if (button.disabled) return;
      button.disabled=true;
      message("");
      try { await handler(event); }
      catch (err) { message(err.message || "请求未完成，请先刷新核对。",true); }
      finally { button.disabled=false; }
    };
  }

  function button(text,handler,style) {
    const b=elem("button",text,style);
    b.type="button";
    b.onclick=act(b,handler);
    return b;
  }
  const post=(path,body)=>request(base,token,path,body);
  const identity=row=>({tenant_id:overview.tenants[0].tenant_id,subject:row.subject,device_id:row.device_id});
  const change=async(path,body,confirmation)=>{
    if (confirmation && !window.confirm(confirmation)) return;
    clearPanels();
    await post(path,body);
    await refresh();
    message("已保存，最新状态已载入。");
  };
  function pagination(container, offset, hasNext, load) {
    const left=button("上一页",()=>load(offset-50));
    const right=button("下一页",()=>load(offset+50));
    left.disabled=offset===0;
    right.disabled=!hasNext;
    $(container).replaceChildren(left,elem("span","第 "+(offset/50+1)+" 页"),right);
  }
  function row(body,values) {
    const tr=elem("tr");
    for (const value of values) {
      const cell=elem("td");
      cell.append(value);
      tr.append(cell);
    }
    $(body).append(tr);
  }
  function empty(body,columns,text) {
    const tr=elem("tr"),cell=elem("td",text);
    cell.colSpan=columns;
    tr.append(cell);
    $(body).append(tr);
  }
  async function pair(item) {
    clearPanels();
    const version=panelVersion;
    const data=await post("pair",identity(item));
    if(version!==panelVersion || !token)return;
    const {tenant_id,subject,device_id,public_key_hex,pairing_code}=data;
    $("pair-label").textContent=subject+" · "+device_id+"，有效至 "+shortTime(data.expires_at);
    $("public-key").textContent=public_key_hex;
    $("pair-json").value=JSON.stringify({tenant_id,subject,device_id,public_key_hex,pairing_code});
    $("pair-panel").hidden=false;
    clearTimer=setTimeout(clearPanels,Math.max(0,data.expires_at-Date.now()));
    $("copy-pair").focus();
    await loadAudit(0);
  }
  $("generate-media").onclick=act($("generate-media"),async()=>{
    clearPanels();
    const version=panelVersion;
    const data=await issueRevocationMedia(base,token);
    if(version!==panelVersion || !token)return;
    $("media-json").value=mediaText(data,overview);
    media=data;
    $("media-label").textContent=data.tenant_id+" · 最低有效序号 "+data.revocation_seq+" · 有效至 "+shortTime(data.expires_at);
    $("media-panel").hidden=false;
    clearTimer=setTimeout(clearPanels,Math.max(0,data.expires_at-Date.now()));
    $("copy-media").focus();
    await loadAudit(0);
  });
  $("copy-media").onclick=act($("copy-media"),async()=>{
    let text;
    try { text=mediaText(media,overview); }
    catch(error) { clearPanels();throw error; }
    const version=panelVersion;
    try {
      await navigator.clipboard.writeText(text);
      if(version===panelVersion)message("撤权介质已复制，请在离线设备上导入。");
    } catch {
      if(version!==panelVersion)return;
      $("media-json").value=text;
      $("media-json").select();
      message("未获剪贴板权限，已选中撤权介质，请手动复制。",true);
    }
  });
  function renderBindings(data) {
    $("bindings").replaceChildren();
    for (const item of data.bindings) {
      const {subject,device_id,department,role,user_active,device_active}=item;
      const actions=elem("div",null,"actions");
      if (user_active && device_active) {
        actions.append(button("生成配对",()=>pair(item)));
        actions.append(button("停用设备",()=>change("revoke",{tenant_id:data.tenants[0].tenant_id,device_id},
          "确认停用设备 "+device_id+"？该设备将无法配对，其他在线设备需要重新登录。"),"danger"));
      } else {
        actions.append(button("重新启用",()=>change("members",{...identity(item),department,role,reactivate:true},
          "确认重新启用账号 "+subject+" 和设备 "+device_id+"？该账号下其他未停用设备也可申请配对。")));
      }
      if (user_active) actions.append(button("停用账号",()=>change("revoke",{tenant_id:data.tenants[0].tenant_id,subject},
        "确认停用 "+subject+" 的全部设备？其他在线设备需要重新登录。"),"danger"));
      row("bindings",[subject,department+" · "+role,device_id,!user_active?"账号停用":!device_active?"设备停用":"已启用",actions]);
    }
    if (!data.bindings.length) empty("bindings",5,"暂无设备，请先保存成员和设备绑定。");
    pagination("member-pages",memberOffset,data.devices>memberOffset+data.limit,async offset=>{
      memberOffset=offset;
      await refresh();
    });
  }

  function renderRole({role,baseline,config}) {
    const form=elem("form",null,"role");
    form.append(elem("h3",role));
    for(const [key,label] of [["allowed_tools","工具"],["allowed_skills","技能"],["allowed_models","模型"]]) {
      const group=elem("fieldset");
      group.append(elem("legend",label));
      for(const id of baseline[key]) {
        const option=elem("label"),input=elem("input");
        input.type="checkbox"; input.name=key; input.value=id; input.checked=config[key].includes(id);
        option.append(input,names[id] ?? id);
        if(key==="allowed_skills"&&overview.mode==="trial") {
          const line=elem("div",null,"permission-row"),lock=elem("input"),required=elem("label");
          lock.type="checkbox";lock.name="mandatory_skills";lock.value=id;
          lock.checked=config.mandatory_skills?.includes(id)??false;
          lock.disabled=!input.checked;
          lock.setAttribute("aria-label",role+"岗位"+names[id]+"不可停用");
          input.onchange=()=>{
            if(!input.checked&&lock.checked) {
              input.checked=true;
              message("请先取消该技能的“不可停用”，再撤销使用权限。",true);
            }
            lock.disabled=!input.checked;
          };
          required.append(lock,"不可停用");
          line.append(option,required);group.append(line);
        } else group.append(option);
      }
      form.append(group);
    }
    const lease=elem("label","离线分钟"),mins=elem("input");
    mins.type="number"; mins.min=0; mins.max=30; mins.value=config.offline_minutes; mins.required=true;
    lease.append(mins);
    const save=elem("button","保存岗位");
    form.append(lease,save);
    form.onsubmit=act(save,async()=>{
      const data=new FormData(form);
      const next={offline_minutes:mins.valueAsNumber};
      for(const key of ["allowed_tools","allowed_skills","allowed_models"]) next[key]=data.getAll(key);
      const locks=data.getAll("mandatory_skills").sort();
      let note="";
      if(overview.mode==="trial"&&!sameList(locks,config.mandatory_skills??[])) {
        next.mandatory_skills=locks;
        note=locks.length?"不可停用的技能为"+locks.map(id=>names[id]).join("、")+"。":"将解除本岗位全部技能的停用限制。";
      }
      await change("role",{role,config:next},"确认调整"+role+"岗位？"+note+"所有在线设备需要重新配对。");
    });
    $("roles").append(form);
  }
  function renderSkill(item) {
    const block=elem("div",null,"skill"),label=elem("label","版本"),select=elem("select");
    for(const version of item.versions) select.add(new Option(version,version,false,version===item.version));
    label.append(select);
    const update=paused=>change("catalog",{skill_id:item.skill_id,version:select.value,paused},
      "确认将"+names[item.skill_id]+"切换到 "+select.value+" 并"+(paused?"暂停":"启用")+"？所有在线设备需要重新配对。");
    block.append(elem("h3",names[item.skill_id]),elem("span",item.roles.join("、")+" · "+(item.paused?"暂停":"启用")),
      elem("span",null,"spacer"),label,button("应用版本",()=>update(Boolean(item.paused))),
      button(item.paused?"恢复":"暂停",()=>update(!item.paused),item.paused?"":"danger"));
    $("skill-list").append(block);
  }
  function renderDelivery(data) {
    $("delivery-tab").hidden=data.mode!=="trial";
    $("kit-public-key").textContent=data.mode==="trial"?data.public_key_hex:"";
    if(data.mode!=="trial")return;
    clearRegistration();
    pagination("delivery-pages",memberOffset,data.devices>memberOffset+data.limit,async offset=>{
      memberOffset=offset;
      await refresh();
    });
    const device=$("pilot-device"),scope=$("pilot-scope"),skill=$("pilot-skill"),version=$("pilot-version");
    const active=data.bindings.filter(row=>row.user_active&&row.device_active);
    const selected=()=>active.find(row=>row.device_id===device.value);
    const options=()=>selected()?availableSkills(data,selected()):[];
    const skillInfo=()=>options().find(item=>item.skill_id===skill.value);
    function versions() {
      const item=skillInfo();
      version.replaceChildren(new Option("请选择版本",""));
      for(const v of item?.versions??[])version.add(new Option(v,v));
      $("pilot-effective").textContent=item?
        "所选设备当前使用 "+item.version+"（"+item.source+"）。选定旧版本并应用即可回滚。":
        "请先选择已启用的设备及技能。试投或撤销后，所有在线设备需要重新配对。";
    }
    function skills() {
      const list=options();
      skill.replaceChildren(new Option(selected()&&!list.length?"暂无可用技能":"请选择技能",""));
      for(const item of list)skill.add(new Option(names[item.skill_id],item.skill_id));
      scope.value="";
      versions();
    }
    device.replaceChildren(new Option(active.length?"请选择成员与设备":"本页暂无已启用设备",""));
    for(const row of active)device.add(new Option(row.subject+" / "+row.device_id+" · "+row.role,row.device_id));
    device.onchange=skills;
    skill.onchange=versions;
    skills();
    const confirmTarget=target=>target.subject+(target.device_id?" 的设备 "+target.device_id:" 的全部设备");
    $("pilot").onsubmit=act($("save-pilot"),async()=>{
      const binding=selected(),item=skillInfo();
      if(!binding||!["member","device"].includes(scope.value)||!item?.versions.includes(version.value)) {
        throw Error("请核对试投成员、范围、技能和版本。");
      }
      const payload={subject:binding.subject,skill_id:item.skill_id,version:version.value};
      if(scope.value==="device")payload.device_id=binding.device_id;
      await change("pilot",payload,"确认为 "+confirmTarget(payload)+" 试投"+names[item.skill_id]+" "+version.value+
        "？设备设置优先，所有在线设备需要重新配对。");
    });
    $("pilot-targets").replaceChildren();
    for(const target of data.pilot_targets) {
      const {subject,device_id,skill_id,version}=target;
      const remove={subject,skill_id,version:null};
      if(device_id)remove.device_id=device_id;
      const cancel=button("撤销试投",()=>change("pilot",remove,
        "确认撤销 "+confirmTarget(target)+" 的"+names[skill_id]+"试投？将恢复上一级版本，所有在线设备需要重新配对。"),"danger");
      row("pilot-targets",[subject,device_id?"设备 "+device_id:"全部设备",names[skill_id],version,cancel]);
    }
    if(!data.pilot_targets.length)empty("pilot-targets",5,"本页成员和设备暂无试投。");
  }

  let kitVersion=0,exporting=false;
  const selectedSkills=()=>Array.from($("kit-skills").querySelectorAll("input:checked"),node=>node.value);
  function updateExport() {
    $("download-kit").disabled=exporting||$("kit-panel").hidden||!selectedSkills().length;
  }
  function clearRegistration(keepInput=false) {
    kitVersion++;
    if(!keepInput)$("registration").value="";
    $("kit-panel").hidden=true;
    $("kit-skills").replaceChildren();
    $("kit-identity").textContent="";
    updateExport();
  }
  $("copy-kit-key").onclick=act($("copy-kit-key"),async event=>{
    if(!event.isTrusted||!token||$("delivery").hidden||overview.mode!=="trial")return;
    const key=$("kit-public-key");
    const version=panelVersion;
    try {
      await navigator.clipboard.writeText(key.textContent);
      if(version===panelVersion)message("已复制企业签名公钥，请通过独立可信渠道交付。");
    } catch {
      if(version!==panelVersion)return;
      key.focus();
      window.getSelection()?.selectAllChildren(key);
      message("未获剪贴板权限，请手动复制企业签名公钥。",true);
    }
  });
  $("registration").oninput=()=>{clearRegistration(true);message("");};
  $("clear-registration").onclick=()=>{clearRegistration();message("");$("registration").focus();};
  $("read-registration").onclick=act($("read-registration"),()=>{
    clearRegistration(true);
    const {registration,role,offline_minutes,skills}=registrationScope($("registration").value,overview);
    $("kit-identity").textContent=[registration.tenant_id,registration.subject,registration.device_id,role,
      "授权 "+offline_minutes+" 分钟"].join(" · ");
    for(const item of skills) {
      const label=elem("label"),input=elem("input");
      input.type="checkbox";
      input.value=item.skill_id;
      input.onchange=()=>{kitVersion++;updateExport();};
      label.append(input,names[item.skill_id]+" "+item.version+" · "+item.source+(item.mandatory?" · 不可停用":""));
      $("kit-skills").append(label);
    }
    $("kit-panel").hidden=false;
    $("kit-skills").querySelector("input").focus();
  });
  $("download-kit").onclick=async event=>{
    if(!event.isTrusted||$("download-kit").disabled||$("delivery").hidden||!token)return;
    const version=kitVersion;
    exporting=true;
    updateExport();
    message("");
    try {
      await downloadOfflineKit(base,token,overview,$("registration").value,selectedSkills(),true,(blob,name)=>{
        if(!token||version!==kitVersion||$("delivery").hidden)return;
        saveBlob(blob,name);
        message("已请求下载 kit.json。请核对文件，只交给本次登记的设备。");
      });
      if(token&&version===kitVersion)await loadAudit(0);
    } catch(err) {
      if(token&&version===kitVersion)message(err.message||"签发失败，请刷新后核对操作记录。",true);
    } finally { exporting=false;updateExport(); }
  };

  function saveBlob(blob,name) {
    const url=URL.createObjectURL(blob);
    const link=elem("a");
    link.href=url;link.download=name;
    document.body.append(link);
    try { link.click(); }
    finally { link.remove();setTimeout(()=>URL.revokeObjectURL(url),1000); }
  }

  function renderPending(item) {
    const block=elem("div",null,"pending-row");
    block.append(elem("h3",item.request_id+" · "+(item.status==="reserved"?"执行中":"待核对")),
      elem("p",shortTime(item.ts)+" · 预占 "+item.reserve+" 分 · "+item.model),elem("code",item.payload_digest));
    if (item.status==="needs_review") {
      const form=elem("form",null,"fields"),proof=elem("input"),amount=elem("input");
      amount.type="number"; amount.min=0; amount.max=item.reserve; amount.required=true;
      proof.maxLength=100; proof.required=true;
      const ref=elem("label","核对凭证编号"),cost=elem("label","确认结算（分）"),submit=elem("button","确认结算");
      ref.append(proof); cost.append(amount); form.append(ref,cost,submit);
      form.onsubmit=act(submit,()=>change("resolve",{
        request_id:item.request_id,payload_digest:item.payload_digest,
        settled_cents:amount.valueAsNumber,evidence_id:proof.value.trim(),
      },"确认已核对上游记录，按 "+amount.value+" 分结算？操作完成后不可重复结算。"));
      block.append(form);
    }
    $("pending").append(block);
  }

  async function loadAudit(offset) {
    const data=await fetchAudit(base,token,offset);
    auditOffset=offset;
    $("audit").replaceChildren();
    for(const item of data.logs) row("audit",[String(item.id),shortTime(item.ts),events[item.event] ?? item.event,item.ref || "—"]);
    if (!data.logs.length) empty("audit",4,"本页暂无操作记录。");
    pagination("audit-pages",offset,data.logs.length===data.limit,loadAudit);
  }
  async function refresh() {
    clearPanels();
    const [data]=await Promise.all([fetchOverview(base,token,memberOffset),loadAudit(auditOffset)]);
    overview=data;
    $("revocation").hidden=data.mode!=="trial";
    const company=data.tenants[0];
    $("mode").textContent=modeName(data);
    $("tenant").textContent=company.tenant_id;
    const route={loopback:"本机模型已配置",simulated:"模拟模型",unconfigured:"未配置模型"}[data.model_route];
    $("status-badge").textContent="策略序号 "+data.revocation_seq+" · "+route+" · "+(data.budget_db_online?"允许新请求":"新请求冻结");
    $("member-count").textContent=data.users+" / "+data.devices;
    $("skill-count").textContent=data.catalog_count;
    $("remaining").textContent=format(company.budget_remaining_cents);
    $("holds").textContent=data.ledger_count-data.settlements;
    renderBindings(data);
    renderDelivery(data);
    $("roles").replaceChildren(); data.roles.forEach(renderRole);
    $("skill-list").replaceChildren(); data.catalog.forEach(renderSkill);
    $("budget-state").textContent=data.budget_db_online?"新请求已开放":"新请求已冻结";
    $("freeze").textContent=data.budget_db_online?"冻结新请求":"恢复新请求";
    $("amount").value=company.quota_cents;
    $("costs").textContent="已结算 "+format(data.spent_cents)+" 分，预占 "+format(data.reserved_cents)+" 分。仅计算试用额度，不产生实际费用。";
    $("pending").replaceChildren(); data.pending.forEach(renderPending);
    if (!data.pending.length) $("pending").append(elem("p","暂无待结算请求。"));
  }
  $("login").onsubmit=act($("login").querySelector("button"),async()=>{
    token=$("admin-token").value.trim(); $("admin-token").value="";
    try { await refresh(); } catch(err) { token=""; throw err; }
    $("access").hidden=true; $("console").hidden=false; $("logout").hidden=false;
    sessionTimer=setTimeout(logout,30*60_000);
    $("refresh").focus();
  });
  $("member").onsubmit=act($("member").querySelector("button"),async()=>{
    const item=Object.fromEntries(new FormData($("member")));
    await change("members",{...identity(item),role:item.role,department:item.department},
      "确认保存 "+item.subject+" 的设备和岗位？同一成员其他设备的岗位会同步调整，在线设备需重新配对。");
  });
  $("quota").onsubmit=act($("quota").querySelector("button"),()=>change("quota",{quota_cents:$("amount").valueAsNumber},
    "确认将总试用额度调整为 "+$("amount").value+" 分？"));
  $("freeze").onclick=act($("freeze"),()=>change("budget-db-status",{online:!overview.budget_db_online},
    overview.budget_db_online?"确认冻结新请求？已发送的请求仍将完成结算。":"确认已核对数据，恢复新请求？"));
  $("download-diagnostics").onclick=act($("download-diagnostics"),async event=>{
    const version=panelVersion;
    await downloadDiagnostic(base,token,event?.isTrusted,(blob,name)=>{
      if(!token || version!==panelVersion || $("events").hidden)return;
      saveBlob(blob,name);
      message("已请求下载脱敏诊断，请在浏览器中核对文件。");
    });
    if(event?.isTrusted && version===panelVersion && token)await loadAudit(0);
  });
  $("refresh").onclick=act($("refresh"),async()=>{await refresh();message("数据已更新。");});
  for(const n of document.querySelectorAll("nav button")) n.onclick=()=>{
    clearPanels();message("");
    for(const b of document.querySelectorAll("nav button")) {
      if (b===n) b.setAttribute("aria-current","page"); else b.removeAttribute("aria-current");
      $(b.dataset.view).hidden=b!==n;
    }
  };
  fetch("/health",{signal:AbortSignal.timeout(5000),redirect:"error"}).then(async r=>{
    if (!r.ok) throw Error();
    $("mode").textContent=modeName(await r.json());
  }).catch(()=>{ $("mode").textContent="服务暂不可用"; });
}
