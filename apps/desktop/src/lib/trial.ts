import {invoke} from "@tauri-apps/api/core";
import type {TrialSkill,SkillKind} from "./skillRuntime";

export type Identity={tenant_id:string;subject:string;device_id:string;role:string;expires_at:number;port:number;scope:string;offline?:boolean;isolated?:Record<string,string>};
export type Pairing={tenant_id:string;subject:string;device_id:string;pairing_code:string;public_key_hex:string;port?:number};
export type FileInfo={name:string;size:number;sha256:string};
export type Attachment=FileInfo & {id:string;expires_at:number};
export type OfficeOptions={project:string;period:string;title:string;next_week:string;previous_pct:number|null;planned_pct:number|null;page_titles:string[];page_notes:string[]};
export type Phase="preparing"|"interrupted"|"awaiting"|"failed"|"review"|"publishing"|"done"|"cancelled";
export const phases:Record<Phase,string>={preparing:"处理中",interrupted:"已中断",awaiting:"待补材料",failed:"未完成",review:"待确认",publishing:"待核对",done:"已完成",cancelled:"已取消"};
export type JobProgress={phase:"checking"|"planning"|"executing"|"verifying"|"inference";label:string;completed:number;total:number};
export type Header={id:string;progress?:JobProgress;fee_pending?:boolean;title:string;project:string;status:Phase;skill_name:string;files:FileInfo[];generation:number;revision:number;created_at:number;updated_at:number};
export type Publication={request_id:string;receipt_id:string;target:string;sha256:string;at:number;revision:number;inputs:string[];skill_digest:string};
export type Review={request_id:string;route:"enterprise"|"local";model:string;status:"settled"|"pending"|"needs_review"|"failed"|"cancelled";fields:Record<string,number>;output:string;error:string;tokens:number|null;cost_cents:number|null;revision:number};
export type WorkflowBatch={
  digest:string;started:number;actions:string[];completed:{label:string;receipt:string}[];
  rejected:string;checklist:string[];confirmed:boolean;
};
export type Job={
  unavailable?:boolean;
  head:Header;skill:Pick<TrialSkill,"skill_id"|"name"|"kind"|"version"|"digest"|"title"|"note"|"activation_id"|"project">|null;
  options:OfficeOptions;preview:unknown;sha256:string;extension:string;warnings:string[];can_finalize:boolean;
  error:string;steps:{at:number;revision:number;label:string}[];receipt:Publication|null;inference:Review|null;
  approved_fields:Record<string,number>|null;batch?:WorkflowBatch|null;
};
export type Ticket={id:string;task_id:string;generation:number;revision:number;sha256:string;target:string;bytes:number;expires_at:number};
export type FormatPreference={project:string;revision:string};
export type Draft={title:string;skill_pin?:string;skill_version?:string;skill_digest?:string;skill_id:string;preference?:FormatPreference;preference_invalid?:boolean;files:Attachment[];options:OfficeOptions;useModel:boolean};
export const blankOptions=():OfficeOptions=>({project:"",title:"",period:"",previous_pct:null,planned_pct:null,next_week:"",page_notes:[],page_titles:[]});
export const blankDraft=():Draft=>({title:"",skill_id:"",options:blankOptions(),files:[],useModel:false});
export const timeText=(timestamp:number)=>new Date(timestamp).toLocaleString("zh-CN",{month:"2-digit",day:"2-digit",hour:"2-digit",minute:"2-digit",hour12:false});
export const byteText=(n:number)=>n>=1048576?(n/1048576).toFixed(1)+" MB":n>=1024?Math.ceil(n/1024)+" KB":n+" B";
export const titleFor=(k?:SkillKind)=>k==="recon"?"核对流水与台账":k==="weekly"?"整理项目周报":k==="minutes"?"整理会议纪要":"";
export const descFor=(k?:SkillKind)=>k==="recon"?"按顺序选择流水、台账各一份，支持 CSV 或 XLSX。":k==="weekly"?"先选进度表，再选两张 PNG 或 JPEG 照片。":k==="minutes"?"选择一份 TXT、Markdown 或普通 DOCX 会议记录。":"";
export function inferKind(files:Attachment[],title:string):SkillKind|undefined{
  const ext=files.map(f=>f.name.toLowerCase().split(".").pop()??"");
  const tables=ext.filter(t=>t==="csv"||t==="xlsx").length;
  if(tables===2&&ext.length===2)return "recon";
  if(ext.length===1&&["docx","md","txt"].includes(ext[0]))return "minutes";
  if(title.includes("周报")||title.includes("进度")||tables===1&&ext.some(t=>["jpg","jpeg","png"].includes(t)))return "weekly";
  if(title.includes("对账")||title.includes("流水")||title.includes("收款"))return "recon";
  if(title.includes("纪要")||title.includes("会议"))return "minutes";
}
export const newId=()=>Array.from(crypto.getRandomValues(new Uint8Array(20)),b=>b.toString(16).padStart(2,"0")).join("");
export function combined(before:Attachment[],next:Attachment[]){
  const all=[...before,...next];
  if(all.length>3)throw Error("每次最多 3 份材料。请先移除不需要的附件。");
  if(all.reduce((sum,x)=>sum+x.size,0)>32*1024*1024)throw Error("本次材料合计超过 32 MiB。");
  return all;
}
export const currentIdentity=()=>invoke<Identity|null>("current_identity");
export const pair=(info:Pairing)=>invoke<Identity>("pair_workspace",{info});
export const enterOffline=(scope:string)=>invoke<Identity>("enter_offline_workspace",{scope});
export const importRevocation=(scope:string,media:string)=>invoke<number>("import_revocation",{scope,media});
export const logout=()=>invoke<void>("logout_workspace");
export const pickFiles=()=>invoke<Attachment[]>("pick_business_files");
export const workspace=()=>invoke<{identifier:string;data_root:string;subdirs:string[]}>("workspace_info");
export function trial(scope:string) {
  const call=<T>(name:string,args:Record<string,unknown>={})=>invoke<T>(name,{scope,...args});
  return {
    history:()=>call<Header[]>("trial_history"),
    job:(id:string,revision?:number)=>call<Job>("trial_job",{id,revision:revision??null}),
    sample:(example:string)=>call<Attachment[]>("sample_attachments",{example}),
    checkPreference:async(p:FormatPreference,skillId:string)=>{
      const row=await call<{project:string;applied_skill:string|null}>("list_project_library",{project:p.project,query:"",useRevision:p.revision,preferenceOnly:true});
      return row.project===p.project&&row.applied_skill===skillId;
    },
    create:(id:string,d:Draft,port:number|null)=>call<Job>("trial_create",{request:{id,title:d.title.trim(),skill_id:d.skill_id,skill_pin:d.skill_pin,skill_digest:d.skill_digest,preference:d.preference,files:d.files.map(f=>f.id),options:d.options,model_port:d.useModel?port:null}}),
    revise:(h:Header,d:Draft,port:number|null)=>call<Job>("trial_revise",{request:{id:h.id,generation:h.generation,skill_id:d.skill_id,skill_pin:d.skill_pin,skill_digest:d.skill_digest,files:d.files.map(f=>f.id),options:d.options,model_port:d.useModel?port:null}}),
    photos:(j:Job)=>call<string[]>("trial_photos",{id:j.head.id,revision:j.head.revision,sha:j.sha256}),
    action:(h:Header,action:"check_output"|"reveal"|"cancel"|"check_model"|"acknowledge")=>call<Job>("trial_action",{id:h.id,generation:h.generation,action}),
    review:(j:Job,port:number|null)=>call<Job>("trial_model",{id:j.head.id,generation:j.head.generation,sha:j.sha256,port}),
    prepare:(j:Job,internal:boolean)=>call<Ticket|null>("trial_prepare",{id:j.head.id,generation:j.head.generation,sha:j.sha256,internal}),
    confirm:(ticket:string)=>call<Job>("trial_confirm",{ticket}),
  };
}
export type TrialApi=ReturnType<typeof trial>;
