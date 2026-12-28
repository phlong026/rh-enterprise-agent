import {useEffect,useRef,useState} from "react";
import {Icon} from "../components/Icon";
import {Attachments,OfficeFields} from "../components/InputCard";
import {blankDraft,byteText,combined,descFor,pickFiles,phases,timeText,type Attachment,type Draft,type Job,type Ticket,type TrialApi} from "../lib/trial";
import type {TrialSkill} from "../lib/skillRuntime";
import OfficePreview from "./OfficePreview";

type Props={api:TrialApi;job:Job;skills:TrialSkill[];update:(j:Job)=>void;port:number|null;managed:boolean;refresh:()=>void;onSettings:()=>void;dropped?:Attachment[];onDropHandled?:()=>void};
const labels:Record<string,string>={action_count:"行动项数",diff_cents:"净差（分）",actual_pct:"实际完成率（%）",plan_pct:"计划完成率（%）"};
const editable=(j:Job):Draft=>({...blankDraft(),title:j.head.title,options:j.options,skill_id:j.skill?.skill_id??""});
const terminal=(j:Job)=>["done","cancelled","publishing"].includes(j.head.status);
const textError=(err:unknown)=>err instanceof Error?err.message:String(err);

function Steps({job}:{job:Job}){
 return <details className="job-log">
   <summary>处理记录 · {job.steps.length} 项</summary>
   <ol>{job.steps.map((s,i)=><li key={i}><time>{timeText(s.at)}</time>{s.label}</li>)}</ol>
   <div className="facts"><span>任务号</span><code data-testid="task-receipt">{job.head.id}</code>
    {job.skill&&<><span>技能摘要</span><code>{job.skill.digest}</code><span>生效回执</span><code>{job.skill.activation_id}</code></>}
    {job.head.files.map((f,i)=><div className="fact" key={i}><span>原件 {i+1}</span><code>{f.sha256}</code></div>)}
    {job.sha256&&<><span>草稿摘要</span><code>{job.sha256}</code></>}
   </div>
 </details>;
}

function Approval({ticket:t,j,confirm,close,busy}:{ticket:Ticket;j:Job;confirm:()=>void;close:()=>void;busy:boolean}){
 const ref=useRef<HTMLDialogElement>(null);
 useEffect(()=>{
   const dialog=ref.current;
   if(typeof dialog?.showModal==="function")dialog.showModal();else dialog?.setAttribute("open","");
   return()=>{if(dialog?.open&&typeof dialog.close==="function")dialog.close();};
 },[]);
 return <dialog ref={ref} className="approval" aria-label="核对另存内容" onCancel={e=>{e.preventDefault();if(!busy)close();}}>
  <h2>确认另存这份草稿？</h2><p>只新建一个文件，不覆盖原件或同名文件。</p>
  <div className="facts">
   <span>文件位置</span><strong>{t.target}</strong>
   <span>版本</span><span>V{t.revision} · {j.extension.toUpperCase()} · {byteText(t.bytes)}</span>
   <span>使用材料</span><span>{j.head.files.map(f=>f.name).join("、")}</span>
   <span>使用技能</span><span>{j.skill?.name} v{j.skill?.version}</span>
   <span>SHA-256</span><code>{t.sha256}</code>
   <span>模型</span><span>本次只写入已核对的本机草稿，不调用模型。</span>
   <span>确认有效至</span><span>{timeText(t.expires_at)}</span>
  </div>
  <div className="row end"><button className="soft-btn" disabled={busy} onClick={close}>返回草稿</button><button className="dark-btn" disabled={busy} onClick={confirm}>确认另存</button></div>
 </dialog>;
}

export default function PreviewView({api,job:j,skills,update,port,managed,refresh,onSettings,dropped,onDropHandled}:Props){
 const h=j.head;
 const [old,setOld]=useState<Job|null>(null);
 const [page,setPage]=useState(1);
 const [photos,setPhotos]=useState<string[]>([]);
 const [draft,setDraft]=useState<Draft>(()=>editable(j));
 const [edit,setEdit]=useState(h.status==="awaiting"||h.status==="failed"||h.status==="review"&&!j.can_finalize);
 const [busy,setBusy]=useState("");
 const [error,setError]=useState("");
 const [notice,setNotice]=useState("");
 const [ticket,setTicket]=useState<Ticket|null>(null);
 const [stop,setStop]=useState(false);
 const [consent,setConsent]=useState(false);
 const running=useRef(false),oldRequest=useRef(0),mounted=useRef(true);
 const version=old??j;
 const current=skills.find(s=>s.skill_id===draft.skill_id)??(!draft.skill_id?undefined:j.skill);
 const review=j.inference;
 const pending=review?.status==="pending"||review?.status==="needs_review";
 const locked=terminal(j)||pending;
 const approve=!old&&!edit&&!locked&&h.status==="review"&&j.can_finalize;
 const validTicket=ticket&&ticket.generation===h.generation&&ticket.task_id===h.id&&ticket.sha256===j.sha256;
 useEffect(()=>{mounted.current=true;return()=>{mounted.current=false;oldRequest.current++;};},[]);
 useEffect(()=>{setTicket(null);setConsent(false);setStop(false);setOld(null);oldRequest.current++;},[h.generation,h.id]);
 useEffect(()=>{
   if(!dropped?.length)return;
   if(locked){setError("当前任务不可修改，请返回新任务添加材料。");}
   else{try{setDraft({...draft,files:combined(draft.files,dropped)});setEdit(true);setOld(null);setTicket(null);}catch(e){setError(textError(e));}}
   onDropHandled?.();
 },[dropped]);
 useEffect(()=>{
   let live=true;setPhotos([]);
   if(version.extension==="pptx"&&version.sha256)api.photos(version).then(rows=>{if(live)setPhotos(rows);}).catch(e=>{if(live)setError(textError(e));});
   return()=>{live=false;};
 },[api,version.head.id,version.head.revision,version.sha256]);
 async function run(name:string,work:()=>Promise<void>){
   if(running.current)return;
   running.current=true;setBusy(name);setError("");setNotice("");
   try{await work();}catch(e){if(mounted.current)setError(textError(e));refresh();}
   finally{running.current=false;if(mounted.current)setBusy("");}
 }
 function changeVersion(value:number){
   const seq=++oldRequest.current;setTicket(null);setConsent(false);setEdit(false);setError("");setOld(null);
   if(value===h.revision&&j.sha256)return;
   setBusy("正在读取历史版本");
   api.job(h.id,value).then(v=>{if(seq===oldRequest.current&&v.head.id===h.id&&v.head.revision===value)setOld(v);})
    .catch(e=>{if(seq===oldRequest.current)setError(textError(e));})
    .finally(()=>{if(seq===oldRequest.current)setBusy("");});
 }
 function accept(next:Job){
   if(!mounted.current||next.head.id!==h.id)return;
   update(next);setTicket(null);setConsent(false);setOld(null);
   setEdit(next.head.status==="failed"||next.head.status==="awaiting"||next.head.status==="review"&&!next.can_finalize);
   setDraft(editable(next));refresh();
 }
 function prepare(internal:boolean){
   void run("正在核对另存位置",async()=>{
     const t=await api.prepare(j,internal);
     if(t&&t.task_id===h.id&&t.generation===h.generation&&t.sha256===j.sha256)setTicket(t);
   });
 }
 function confirm(){
   if(!ticket||!validTicket)return;
   void run("正在另存并复读",async()=>{try{accept(await api.confirm(ticket.id));}finally{setTicket(null);}});
 }
 const canRevise=!old&&!locked&&h.status!=="preparing";
 const pick=()=>run("正在选择材料",async()=>{const files=await pickFiles();setDraft({...draft,files:combined(draft.files,files)});});
 const showOriginal=()=>{setOld(null);setEdit(false);setDraft(editable(j));setTicket(null);};
 return <div className="task-page page-width">
   <header className="task-heading"><div><h1>{h.title}</h1><p>{h.project||"未归档"}　·　{timeText(h.updated_at)}</p></div><span className={"phase "+h.status}>{phases[h.status]}</span></header>
   <section className="task-source">
    <div className="row">{h.files.map((f,i)=><span key={i} className="source-file" title={f.name}><Icon name="file" size={15}/><span>{f.name}</span></span>)}</div>
    {j.skill&&<div className="row"><Icon name="skills" size={16}/><strong>{j.skill.name}</strong><small>v{j.skill.version}</small></div>}
    {j.steps.length>0&&<p className="latest"><Icon name={h.status==="failed"?"info":"check"} size={16}/>{j.steps[j.steps.length-1].label}</p>}
    <Steps job={j}/>
   </section>
   {(error||j.error)&&<div className="form-error alert-box" role="alert">{error||j.error}</div>}
   {notice&&<p className="success" role="status">{notice}</p>}
   {h.revision>0&&<div className="version-line">
       <strong>{version.extension?version.extension.toUpperCase():"历史草稿"}</strong>
       <select aria-label="草稿版本" value={old?.head.revision??(j.sha256?h.revision:0)} disabled={!!busy} onChange={e=>changeVersion(Number(e.target.value))}>
        {!j.sha256&&<option value={0} disabled>选择历史版本</option>}
        {Array.from({length:h.revision},(_,i)=>h.revision-i).map(n=><option value={n} key={n}>草稿 V{n}{n===h.revision&&j.sha256?" · 当前":""}</option>)}
       </select>
       <div className="grow"/>
       {old?<button className="soft-btn" onClick={showOriginal}>返回当前任务</button>:canRevise&&!edit&&<button className="soft-btn" onClick={()=>{setEdit(true);setTicket(null);}}><Icon name="home" size={15}/>修改草稿</button>}
       {approve&&<button className="dark-btn" disabled={!!busy} onClick={()=>prepare(false)}><Icon name="check" size={15}/>另存为</button>}
    </div>}
   {old&&<p className="warning">历史版本只读，请返回当前任务后修改或另存。</p>}
   {version.warnings.map((w,n)=><p className="warning" key={n}>{w}</p>)}
   {version.preview!==null&&version.skill&&<OfficePreview kind={version.skill.kind} preview={version.preview} revision={version.head.revision} page={page} onPageChange={setPage} photos={photos}/>}
   {approve&&<div className="row end after-preview"><button className="link-btn" disabled={!!busy} onClick={()=>prepare(true)}><Icon name="projects" size={16}/>保存到本机成果目录</button></div>}
   {!old&&edit&&canRevise&&<section className="paper edit-block">
      <h2>{j.sha256?"修改并生成新版本":"补充任务材料"}</h2>
      <label className="stack">使用技能
      <select value={draft.skill_id} onChange={e=>setDraft({...draft,skill_id:e.target.value})}>
        <option value="">请选择已生效的技能</option>
        {skills.map(s=><option key={s.skill_id} value={s.skill_id}>{s.name} · {s.source==="personal"?"个人":s.source==="enterprise"?"企业":"内置"} v{s.version}</option>)}
      </select></label>
      <p>{descFor(current?.kind)}</p>
      <Attachments draft={draft} change={setDraft}/>
      <div className="row"><button className="soft-btn" disabled={!!busy} onClick={pick}><Icon name="projects" size={16}/>{draft.files.length?"追加文件":h.files.length?"重新选取材料":"选择本机文件"}</button>
       {h.files.length>0&&<span className="small-hint">{draft.files.length?"本次所选将整组替换原材料":"未重新选择时沿用以上原件"}</span>}</div>
      <OfficeFields kind={current?.kind} page={page} options={draft.options} update={options=>setDraft({...draft,options})}/>
      <div className="row end">{j.sha256&&<button className="soft-btn" onClick={showOriginal} disabled={!!busy}>放弃修改</button>}
       <button className="dark-btn" disabled={!!busy||!draft.skill_id||(!draft.files.length&&!h.files.length)} onClick={()=>run("正在生成草稿",async()=>accept(await api.revise(h,draft,port)))}>{j.sha256?"生成新版本":"生成草稿"}</button></div>
   </section>}
   {!old&&!edit&&(j.approved_fields||review)&&<section className="model-review paper">
     <h2><Icon name="model"/>{managed?"企业模型复核":"本机模型复核"}</h2>
     {review&&<>
       {review.output&&<p className="advice">{review.output}</p>}{review.error&&<p className="warning">{review.error}</p>}
       <small>{review.status==="settled"?"已结算":pending?"待核对":"未完成"}{review.tokens!==null?" · "+review.tokens+" tokens":""}{review.cost_cents!==null?(managed?" · "+review.cost_cents+" 试用积分":" · 本机执行"):""}</small>
       <details><summary>请求记录</summary><div className="facts"><span>请求号</span><code>{review.request_id}</code>
         <span>模型标识</span><code>{review.model||"旧版本未记录"}</code></div></details>
       {pending&&<button className="soft-btn" onClick={()=>run("正在核对请求",async()=>accept(await api.action(h,"check_model")))} disabled={!!busy}>{managed?"查询原请求":"停止等待本机模型"}</button>}
     </>}
     {approve&&(!review||["failed","cancelled"].includes(review.status))&&<>
       <p>只发送下列数字，建议单独展示，不写入成果。</p>
       <div className="row">{Object.entries(j.approved_fields??{}).map(([field,value])=><strong key={field}>{labels[field]} {value}</strong>)}</div>
       {managed||port?<><p>{managed?"企业试用网关 · 按测试积分结算":"本机 127.0.0.1:"+port}</p>
        <button className={consent?"dark-btn":"soft-btn"} disabled={!!busy} onClick={()=>consent?run("模型复核中",async()=>accept(await api.review(j,port))):setConsent(true)}>{consent?"确认发送以上数字":"生成复核建议"}</button>
        {consent&&<button className="soft-btn" onClick={()=>setConsent(false)}>取消</button>}</>:<button className="link-btn" onClick={onSettings}>设置本机模型<Icon name="right" size={14}/></button>}
     </>}
   </section>}
   {!old&&j.receipt&&<section className="receipt paper">
     <h2>{h.status==="done"?"成果已另存":"写入结果待核对"}</h2>
     <p className="path">{j.receipt.target}</p>
     <div className="facts"><span>SHA-256</span><code>{j.receipt.sha256}</code><span>请求号</span><code>{j.receipt.request_id}</code><span>回执号</span><code>{j.receipt.receipt_id||"待核对"}</code></div>
     <div className="row"><button className="soft-btn" disabled={!!busy} onClick={()=>run("复查中",async()=>{accept(await api.action(h,"check_output"));setNotice("成果与原回执匹配。");})}>核对成果</button>
     {h.status==="done"&&<button className="dark-btn" disabled={!!busy} onClick={()=>run("正在定位",async()=>{await api.action(h,"reveal");})}>显示文件位置</button>}</div>
   </section>}
   {!old&&<div className="task-foot">
    {busy&&<span role="status">{busy}…</span>}
    {h.status==="preparing"&&<button className="link-btn" onClick={refresh}>刷新进度</button>}
    {!locked&&<button className="link-btn" disabled={!!busy} onClick={()=>stop?run("正在停止",async()=>accept(await api.action(h,"cancel"))):setStop(true)}>{stop?"确认停止并保留历史":"停止任务"}</button>}
    {stop&&<button className="link-btn" disabled={!!busy} onClick={()=>setStop(false)}>继续保留</button>}
   </div>}
   {ticket&&validTicket&&<Approval ticket={ticket} j={j} busy={!!busy} confirm={confirm} close={()=>setTicket(null)}/>}
 </div>;
}
