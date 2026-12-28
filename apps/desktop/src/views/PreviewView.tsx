import {useEffect,useLayoutEffect,useRef,useState} from "react";
import {Icon} from "../components/Icon";
import TaskProgress,{activeProgress,displayPhase} from "../components/TaskProgress";
import {Attachments,OfficeFields} from "../components/InputCard";
import {blankDraft,blankOptions,byteText,combined,descFor,pickFiles,phases,timeText,type Attachment,type Draft,type Job,type Ticket,type TrialApi} from "../lib/trial";
import {inProject,type TrialSkill} from "../lib/skillRuntime";
import {selectSkill as verifyChoice,withSkill} from "../lib/skillSelection";
import OfficePreview from "./OfficePreview";
import RevisionDiff from "./RevisionDiff";
import {WorkflowChecklist,WorkflowReceipts} from "./WorkflowReview";

type Props={api:TrialApi;job:Job;skills:TrialSkill[];update:(j:Job)=>void;port:number|null;managed:boolean;offline?:boolean;refresh:()=>void;revalidate?:()=>void;onSettings:()=>void;dropped?:Attachment[];onDropHandled?:()=>void};
type Operation="current"|"history"|"revise"|"stop"|"model"|"query"|"prepare";
const generating="正在生成草稿";
const labels:Record<string,string>={action_count:"行动项数",diff_cents:"净差（分）",actual_pct:"实际完成率（%）",plan_pct:"计划完成率（%）"};
const editable=(j:Job):Draft=>({...blankDraft(),title:j.head.title,options:j.options,skill_id:j.skill?.skill_id??""});
const terminal=(j:Job)=>["done","cancelled","publishing"].includes(j.head.status);
const needsEdit=(j:Job)=>j.head.status==="interrupted"||j.head.status==="awaiting"||j.head.status==="failed"||j.head.status==="review"&&!j.can_finalize;
const draftKey=(j:Job)=>JSON.stringify([j.head.id,j.head.revision,j.sha256,j.skill?.digest,j.batch?.digest,j.batch?.started,j.batch?.checklist]);
// 预审和每步回执都会推进 generation。首个 preparing 版本即该批次的 started。
const stopKey=(j:Job)=>JSON.stringify([j.head.id,j.head.revision,j.head.status,
 j.head.status==="preparing"?(j.batch?.started??j.head.generation):j.head.generation]);
const matches=(t:Ticket,j:Job)=>t.task_id===j.head.id&&t.generation===j.head.generation&&t.revision===j.head.revision&&t.sha256===j.sha256;
const textError=(err:unknown)=>err instanceof Error?err.message:String(err);

function Steps({job}:{job:Job}){
 return <details className="job-log">
   <summary>处理记录 · {job.steps.length} 条{job.batch&&<span> · 批次已完成 {job.batch.completed.length} / {job.batch.actions.length} 步</span>}</summary>
   <ol>{job.steps.map((s,i)=><li key={i}><time>{timeText(s.at)}</time>{s.label}</li>)}</ol>
   {job.batch&&<WorkflowReceipts batch={job.batch}/>}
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
  {j.inference?.status==="needs_review"&&<p className="warning">模型说明缺失，原请求费用待核对。仅另存已核对的本地成果。</p>}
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

export default function PreviewView({api,job:j,skills,update,port,managed,offline,refresh,revalidate,onSettings,dropped,onDropHandled}:Props){
 const h=j.head;
 const [old,setOld]=useState<Job|null>(null);
 const [page,setPage]=useState(1);
 const [photos,setPhotos]=useState<string[]>([]);
 const [readyFor,setReadyFor]=useState<string|null>(null);
 const [draft,setDraft]=useState<Draft>(()=>editable(j));
 const [edit,setEdit]=useState(()=>needsEdit(j));
 const [busy,setBusy]=useState("");
 const [error,setError]=useState("");
 const [notice,setNotice]=useState("");
 const [ticket,setTicket]=useState<Ticket|null>(null);
 const [stopRequest,setStopRequest]=useState<{key:string;digest?:string}|null>(null);
 const [consent,setConsent]=useState(false);
 const running=useRef<{kind:Operation;id:string;binding:string;stopScope:string}|null>(null);
 const latest=useRef(j);
 const version=old??j;
 const binding=draftKey(j);
 const previewBinding=draftKey(version);
 const previewReady=!old&&!j.unavailable&&!!j.skill&&j.preview!=null&&readyFor===binding;
 const active=skills.find(s=>s.skill_id===j.skill?.skill_id);
 const pinnedProject=j.skill?.project??(active?.digest===j.skill?.digest?active?.project:undefined);
 const usingOriginal=!!j.skill&&draft.skill_id===j.skill.skill_id;
 const replacement=!usingOriginal&&draft.skill_id?verifyChoice(skills,draft):undefined;
 const current=usingOriginal?j.skill:replacement?.skill;
 function selectSkill(skill_id:string){
    const project=draft.options.project;
    // 旧模板填入的标题、备注和复核目标不可当成新技能的用户输入。
    const options=!j.skill?draft.options:{...(skill_id===j.skill.skill_id?j.options:blankOptions()),project};
    const next=withSkill({...draft,options},skills.find(s=>s.skill_id===skill_id&&s.skill_id!==j.skill?.skill_id));
    setDraft({...next,skill_id});
 }
 const review=j.inference;
 const pending=review?.status==="pending"||review?.status==="needs_review";
 const phase=displayPhase(h);
 const inferring=h.status==="review"&&phase==="preparing";
 const progress=!old&&!j.unavailable?activeProgress(h):undefined;
 const locked=terminal(j)||pending||inferring;
 const missing=managed&&review?.route==="enterprise"&&review.status==="needs_review"&&
   review.revision===h.revision&&!!review.request_id&&review.cost_cents===null&&!review.output;
 const complete=!j.batch||(!j.batch.rejected&&j.batch.completed.length===j.batch.actions.length);
 const reviewable=previewReady&&!edit&&(!locked||missing&&!inferring)&&h.status==="review"&&h.revision>0&&!!j.sha256&&j.can_finalize&&complete;
 const approve=reviewable&&(!j.batch?.checklist.length||j.batch.confirmed);
 const validTicket=approve&&ticket&&matches(ticket,j);
 const stopScope=stopKey(j);
 const stop=!locked&&stopRequest?.key===stopScope&&(!stopRequest.digest||stopRequest.digest===j.batch?.digest);
 const canRevise=!old&&!locked&&h.status!=="preparing";
 const interrupt=h.status==="preparing"&&busy===generating;
 useLayoutEffect(()=>{latest.current=j;},[j]);
 useLayoutEffect(()=>()=>{running.current=null;},[]);
 useLayoutEffect(()=>{
   // 旧稿可绑定另一份个人技能。重新聚焦时，当前稿仍有效不能证明旧稿仍获准。
   const closeHistory=()=>{
     const loadingHistory=running.current?.kind==="history";
     if(!old&&!loadingHistory)return;
     if(loadingHistory){running.current=null;setBusy("");}
     if(old){setOld(null);setPhotos([]);}
     setError("");
     setNotice("已关闭历史预览。如需查看，请重新选择草稿版本。");
   };
   window.addEventListener("focus",closeHistory);
   return()=>window.removeEventListener("focus",closeHistory);
 },[old]);
 useLayoutEffect(()=>{
   setTicket(null);setConsent(false);setOld(null);
   const request=running.current;
   if(!request)return;
   const obsolete=request.id!==h.id||request.kind==="history"||
     (request.kind==="stop"?request.stopScope!==stopScope:
      request.binding!==binding&&!(request.kind==="revise"&&h.status==="preparing"));
   if(obsolete){running.current=null;setBusy("");}
 },[h.generation,binding,stopScope,j.unavailable]);
 useLayoutEffect(()=>{
    if(!approve){
      setTicket(null);
      if(running.current?.kind==="prepare"){running.current=null;setBusy("");}
    }
    if(!previewReady)setConsent(false);
 },[approve,previewReady]);
 useLayoutEffect(()=>{setStopRequest(null);},[stopScope]);
 useLayoutEffect(()=>{
   setEdit(needsEdit(j));setDraft(editable(j));setError("");setNotice("");
 },[h.id,h.revision,h.status,j.sha256,j.unavailable]);
 useEffect(()=>{
   if(busy!==generating||h.status==="preparing")return;
   const timer=setInterval(refresh,1800);
   return()=>clearInterval(timer);
 },[busy,h.status,refresh]);
 useEffect(()=>{
   if(!dropped?.length)return;
   if(!canRevise||busy){setError("当前任务不可修改，请返回新任务添加材料。");}
   else{try{setDraft({...draft,files:combined(draft.files,dropped)});setEdit(true);setTicket(null);setConsent(false);setStopRequest(null);}catch(e){setError(textError(e));}}
   onDropHandled?.();
 },[dropped]);
 useLayoutEffect(()=>{
   let live=true;setPhotos([]);
   if(!version.unavailable&&version.extension==="pptx"&&version.sha256)api.photos(version).then(rows=>{if(live)setPhotos(rows);}).catch(e=>{if(live)setError(textError(e));});
   return()=>{live=false;};
 },[api,version.head.id,version.head.revision,version.sha256,version.unavailable]);
 function sameDraft(){
   return latest.current.head.generation===h.generation&&draftKey(latest.current)===binding;
 }
 async function run(name:string,work:(live:()=>boolean)=>Promise<Job|void>,kind:Operation="current"){
   if(running.current){
     const stopBatch=kind==="stop"&&interrupt&&running.current.kind==="revise";
     const checkPending=kind==="query"&&pending&&running.current.kind==="model";
     if(!stopBatch&&!checkPending)return;
   }
   const request={kind,id:h.id,binding,stopScope};
   const live=()=>running.current===request;
   running.current=request;setBusy(name);setError("");setNotice("");setStopRequest(null);
   try{
     const next=await work(live);
     if(!live()||!next||next.head.id!==h.id||next.head.generation<latest.current.head.generation)return;
     if((kind==="current"||kind==="model"||kind==="query")&&draftKey(next)!==binding&&!(next.unavailable&&next.sha256===j.sha256&&next.head.revision===j.head.revision))throw Error("返回结果与当前草稿不符，请重新核对。");
     update(next);setTicket(null);setConsent(false);setOld(null);
     setEdit(needsEdit(next));setDraft(editable(next));refresh();
   }catch(e){
     if(live()){if(sameDraft())setError(textError(e));if(j.sha256)revalidate?.();refresh();}
   }finally{
     if(live()){running.current=null;setBusy("");}
   }
 }
 function changeVersion(value:number){
   setTicket(null);setConsent(false);setEdit(false);setError("");setNotice("");setOld(null);setStopRequest(null);
   if(value===h.revision&&j.sha256)return;
   void run("正在读取历史版本",async live=>{
     const v=await api.job(h.id,value);
     if(live()&&sameDraft()&&v.head.id===h.id&&v.head.revision===value)setOld(v);
   },"history");
 }
 function acknowledge(){
   if(!reviewable||!j.batch?.checklist.length||j.batch.confirmed)return;
   void run("正在确认检查项",async()=>{
     const next=await api.action(h,"acknowledge");
     if(!sameDraft())return;
     if(draftKey(next)!==binding||next.head.generation<=h.generation||!next.batch?.confirmed)
       throw Error("确认结果与当前草稿不符，请刷新后重新核对。");
     return next;
   });
 }
 function prepare(internal:boolean){
   if(!approve)return;
   void run("正在核对另存位置",async live=>{
     const t=await api.prepare(j,internal);
     if(!live()||!sameDraft()||!t)return;
     if(!matches(t,j))throw Error("另存确认与当前草稿不符，请重新选择位置。");
     if(t.expires_at<=Date.now())throw Error("另存确认已过期，请重新选择位置。");
     setTicket(t);
   },"prepare");
 }
 function confirm(){
   if(!ticket||!validTicket)return;
   if(ticket.expires_at<=Date.now()){setTicket(null);setError("另存确认已过期，请重新选择位置。");return;}
   void run("正在另存并复读",async live=>{
     try{return await api.confirm(ticket.id);}finally{if(live())setTicket(null);}
   });
 }
 function requestStop(){
   if(locked||old||(busy&&!interrupt))return;
   if(!stop){setStopRequest({key:stopScope,digest:j.batch?.digest});return;}
   void run("正在停止",async()=>{
     const next=await api.action(h,"cancel");
     if(stopKey(latest.current)!==stopScope)return;
     const sameBatch=h.status==="preparing"
       ?(!j.batch||j.batch.digest===next.batch?.digest)&&(!next.batch||next.batch.started===(j.batch?.started??h.generation))
       :draftKey(next)===binding;
     if(!sameBatch||next.head.status!=="cancelled"||next.head.revision!==h.revision||next.head.generation<=h.generation)
       throw Error("停止结果与当前任务不符，请刷新进度。");
     return next;
   },"stop");
 }
 const pick=()=>run("正在选择材料",async live=>{
   const files=await pickFiles();
   if(live()&&sameDraft())setDraft({...draft,files:combined(draft.files,files)});
 });
 const showOriginal=()=>{setOld(null);setEdit(false);setDraft(editable(j));setTicket(null);setStopRequest(null);};
 const controls=<>
   {h.status==="preparing"&&<button className="link-btn" onClick={refresh}>刷新进度</button>}
   {!locked&&<button className="link-btn" disabled={!!busy&&!interrupt} onClick={requestStop}>{stop?"确认停止并保留历史":"停止任务"}</button>}
   {stop&&<button className="link-btn" disabled={!!busy&&!interrupt} onClick={()=>setStopRequest(null)}>继续保留</button>}
 </>;
 const checkModel=pending&&!offline&&h.status!=="publishing"&&<button className="soft-btn" onClick={()=>run("正在核对请求",()=>api.action(h,"check_model"),"query")} disabled={!!busy&&running.current?.kind!=="model"}>{managed?"查询原请求":"停止等待本机模型"}</button>;
 return <div className="task-page page-width">
   <header className="task-heading"><div><h1>{h.title}</h1><p>{h.project||"未归档"}　·　{timeText(h.updated_at)}</p></div><span className={"phase "+phase}>{phases[phase]}</span></header>
   <section className="task-source">
    <div className="row">{version.head.files.map((f,i)=><span key={i} className="source-file" title={f.name}><Icon name="file" size={15}/><span>{f.name}</span></span>)}</div>
    {version.skill&&<div className="row"><Icon name="skills" size={16}/><strong>{version.skill.name}</strong><small>v{version.skill.version}</small></div>}
    {version.head.status!=="interrupted"&&version.steps.length>0&&<p className="latest"><Icon name={version.head.status==="failed"?"info":"check"} size={16}/>{version.steps[version.steps.length-1].label}</p>}
    {progress&&<div className="task-running" role="group" aria-label="任务进度" data-testid="task-progress">
      <TaskProgress progress={progress}/>
      <div className="progress-actions">{inferring?checkModel:controls}</div>
    </div>}
    <Steps job={version}/>
   </section>
   {(error||version.error)&&<div className="form-error alert-box" role="alert">{error||version.error}</div>}
   {notice&&<p className="success" role="status">{notice}</p>}
   {h.revision>0&&<div className="version-line">
       <strong>{version.extension?version.extension.toUpperCase():"历史草稿"}</strong>
       <select aria-label="草稿版本" value={old?.head.revision??(j.sha256?h.revision:0)} disabled={!!busy} onChange={e=>changeVersion(Number(e.target.value))}>
        {!j.sha256&&<option value={0} disabled>选择历史版本</option>}
        {Array.from({length:h.revision},(_,i)=>h.revision-i).map(n=><option value={n} key={n}>草稿 V{n}{n===h.revision&&j.sha256?" · 当前":""}</option>)}
       </select>
       <div className="grow"/>
       {old?<button className="soft-btn" onClick={showOriginal}>返回当前任务</button>:canRevise&&!edit&&<button className="soft-btn" disabled={!!busy} onClick={()=>{setEdit(true);setTicket(null);setConsent(false);setStopRequest(null);}}><Icon name="home" size={15}/>修改草稿</button>}
       {approve&&<button className="dark-btn" disabled={!!busy} onClick={()=>prepare(false)}><Icon name="check" size={15}/>另存为</button>}
    </div>}
   {old&&<p className="warning">历史版本只读，请返回当前任务后修改或另存。</p>}
   {old&&<RevisionDiff current={j} previous={old}/>}
   {version.warnings.map((w,n)=><p className="warning" key={n}>{w}</p>)}
   {!version.unavailable&&version.preview!==null&&version.skill&&<OfficePreview key={previewBinding} kind={version.skill.kind} preview={version.preview}
       revision={version.head.revision} page={page} onPageChange={setPage} photos={photos}
       onReadyChange={ready=>setReadyFor(ready?previewBinding:null)}/>}
   {version.batch&&<WorkflowChecklist key={JSON.stringify([previewBinding,!!old,edit,previewReady])} batch={version.batch}
      editable={reviewable} busy={!!busy} acknowledge={acknowledge}/>}
   {approve&&<div className="row end after-preview"><button className="link-btn" disabled={!!busy} onClick={()=>prepare(true)}><Icon name="projects" size={16}/>保存到本机成果目录</button></div>}
   {!old&&edit&&canRevise&&<section className="paper edit-block">
      <h2>{j.sha256?"修改并生成新版本":h.status==="interrupted"?"核对材料后重新生成":"补充任务材料"}</h2>
      <label className="stack">使用技能
      <select value={replacement?.error?"":draft.skill_id} onChange={e=>selectSkill(e.target.value)}>
        <option value="">请选择已生效的技能</option>
        {j.skill&&(!pinnedProject||pinnedProject===draft.options.project.trim())&&<option value={j.skill.skill_id}>{j.skill.name} · 本任务 v{j.skill.version}</option>}
        {skills.filter(s=>s.skill_id!==j.skill?.skill_id&&inProject(s,draft.options.project)).map(s=><option key={s.skill_id} value={s.skill_id}>{s.name} · {s.source==="personal"?"个人":s.source==="enterprise"?"企业":"内置"} v{s.version}</option>)}
      </select></label>
      {replacement?.error&&<p className="warning" role="alert">{replacement.error}</p>}
      {usingOriginal&&active&&active.version!==j.skill?.version&&<p className="small-hint">本次修改沿用 v{j.skill?.version}，新任务使用 v{active.version}。</p>}
      {j.skill&&<p className="small-hint">切换技能会重置本次编辑的参数，保留项目和材料。</p>}
      <p>{descFor(current?.kind)}</p>
      <Attachments draft={draft} change={setDraft}/>
      <div className="row"><button className="soft-btn" disabled={!!busy} onClick={pick}><Icon name="projects" size={16}/>{draft.files.length?"追加文件":h.files.length?"重新选取材料":"选择本机文件"}</button>
       {h.files.length>0&&<span className="small-hint">{draft.files.length?"本次所选将整组替换原材料":"未重新选择时沿用以上原件"}</span>}</div>
      <OfficeFields kind={current?.kind} page={page} options={draft.options} update={options=>{
        const project=usingOriginal?pinnedProject:current?.project;
        setDraft(project&&project!==options.project.trim()?withSkill({...draft,options},undefined):{...draft,options});
      }}/>
      <div className="row end">{j.sha256&&<button className="soft-btn" onClick={showOriginal} disabled={!!busy}>放弃修改</button>}
       <button className="dark-btn" disabled={!!busy||!current||(!draft.files.length&&!h.files.length)} onClick={()=>run(generating,()=>api.revise(h,draft,port),"revise")}>{j.sha256?"生成新版本":"生成草稿"}</button></div>
   </section>}
   {!old&&(!edit||pending)&&(j.approved_fields||review)&&<section className="model-review paper">
     <h2><Icon name="model"/>{managed?"企业模型复核":"本机模型复核"}</h2>
     {review&&<>
       {review.output&&<p className="advice">{review.output}</p>}
       {missing?<p className="warning">企业模型说明缺失，费用待核对。系统保留原请求号，不会自动重发。{h.status==="review"&&j.can_finalize?"核对通过后可单独另存本地成果。":""}</p>
         :review.error&&<p className="warning">{review.error}</p>}
       <small>{review.status==="settled"?"已结算":inferring?"复核中":pending?"待核对":"未完成"}{review.tokens!==null?" · "+review.tokens+" tokens":""}{review.cost_cents!==null?(managed?" · "+review.cost_cents+" 试用积分":" · 本机执行"):""}</small>
       <details><summary>请求记录</summary><div className="facts"><span>请求号</span><code>{review.request_id}</code>
         <span>模型标识</span><code>{review.model||"旧版本未记录"}</code></div></details>
       {!(inferring&&progress)&&checkModel}
     </>}
     {offline&&<p>离线期间暂停模型复核和查单。重新配对后可继续查询原请求。</p>}
     {!offline&&reviewable&&(!review||["failed","cancelled"].includes(review.status))&&<>
       <p>只发送下列数字，建议单独展示，不写入成果。</p>
       <div className="row">{Object.entries(j.approved_fields??{}).map(([field,value])=><strong key={field}>{labels[field]} {value}</strong>)}</div>
       {managed||port?<><p>{managed?"企业试用网关 · 按测试积分结算":"本机 127.0.0.1:"+port}</p>
        <button className={consent?"dark-btn":"soft-btn"} disabled={!!busy} onClick={()=>consent?run("模型复核中",()=>api.review(j,port),"model"):setConsent(true)}>{consent?"确认发送以上数字":"生成复核建议"}</button>
        {consent&&<button className="soft-btn" onClick={()=>setConsent(false)}>取消</button>}</>:<button className="link-btn" onClick={onSettings}>设置本机模型<Icon name="right" size={14}/></button>}
     </>}
   </section>}
   {!old&&j.receipt&&<section className="receipt paper">
     <h2>{h.status==="done"?"成果已另存":"写入结果待核对"}</h2>
     <p className="path">{j.receipt.target}</p>
     <div className="facts"><span>SHA-256</span><code>{j.receipt.sha256}</code><span>请求号</span><code>{j.receipt.request_id}</code><span>回执号</span><code>{j.receipt.receipt_id||"待核对"}</code></div>
     <div className="row"><button className="soft-btn" disabled={!!busy} onClick={()=>run("复查中",async live=>{const next=await api.action(h,"check_output");if(live()&&sameDraft()&&next.head.id===h.id)setNotice("成果与原回执匹配。");return next;})}>核对成果</button>
     {h.status==="done"&&<button className="dark-btn" disabled={!!busy} onClick={()=>run("正在定位",async()=>{await api.action(h,"reveal");})}>显示文件位置</button>}</div>
   </section>}
   {!old&&(!progress||busy)&&<div className="task-foot">
    {busy&&<span role="status">{busy}…</span>}
    {!progress&&controls}
   </div>}
   {ticket&&validTicket&&<Approval ticket={ticket} j={j} busy={!!busy} confirm={confirm} close={()=>setTicket(null)}/>}
 </div>;
}
