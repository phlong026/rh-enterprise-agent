import {useState,useEffect,useLayoutEffect,useCallback,useMemo,useRef} from "react";
import {listen} from "@tauri-apps/api/event";
import Sidebar,{type ViewId} from "./components/Sidebar";
import {Icon} from "./components/Icon";
import {invalidatePreference,preferenceMessage,selectSkill,withSkill} from "./lib/skillSelection";
import TodayBoard from "./components/TodayBoard";
import HomeView,{PaperWaves} from "./views/HomeView";
import SkillsView,{type CopyWarnings} from "./views/SkillsView";
import SearchView from "./views/SearchView";
import ProjectsView from "./views/ProjectsView";
import ScheduleView from "./views/ScheduleView";
import PreviewView from "./views/PreviewView";
import SettingsView from "./views/SettingsView";
import {blankDraft,combined,currentIdentity,newId,pickFiles,titleFor,trial,type Attachment,type Draft,type FormatPreference,type Header,type Identity,type Job} from "./lib/trial";
import {inProject,listTrialSkills,matchTrialSkills,skillCopyKey,type TrialSkill} from "./lib/skillRuntime";

const modelKey="rh-trial-loopback-port";
function getPort(){
  try{const p=Number(localStorage.getItem(modelKey));return Number.isInteger(p)&&p>=1024&&p<=65535?p:null;}catch{return null;}
}
type Drop={files?:Attachment[];scope?:string;error?:string};
type WorkProps={identity:Identity|null;switchTo:(v:Identity|null)=>void;initialWarning:string};
function Workbench({identity,switchTo,initialWarning}:WorkProps){
 const scope=identity?.scope??"local";
 const api=useMemo(()=>trial(scope),[scope]);
 const [port,setPort]=useState<number|null>(()=>identity?null:getPort());
 const [view,setView]=useState<ViewId>("home");
 const [draft,setDraft]=useState<Draft>(blankDraft);
 const [rows,setRows]=useState<Header[]>([]);
 const [catalogRows,setSkills]=useState<TrialSkill[]>([]);
 // 工作台按工作区挂载。离开技能页或刷新目录都不能代替对同一副本的成功复核。
 const copyWarnings=useState<CopyWarnings>(()=>new Map());
 const [warnings]=copyWarnings;
 // 保留失效名称供显式点名检查，不能删掉名称后自动改选同类技能。
 const skills=useMemo(()=>catalogRows.map(s=>s.source==="personal"&&s.state==="active"&&warnings.has(skillCopyKey(scope,s))
   ? {...s,state:"needs_recheck" as const}:s),[catalogRows,warnings,scope]);
 const [catalogReady,setCatalogReady]=useState(false);
 const [job,setJob]=useState<Job|null>(null);
 const [board,setBoard]=useState(false);
 const [compact,setCompact]=useState(false);
 const [historyError,setHistoryError]=useState("");
 const [loading,setLoading]=useState(false);
 const [submitBusy,setSubmitBusy]=useState(false);
 const [message,setMessage]=useState("");
 const [error,setError]=useState(initialWarning);
 const [dropped,setDropped]=useState<Attachment[]>([]);
 const [over,setOver]=useState(false);
 const live=useRef(true),navigation=useRef(0),historySeq=useRef(0),skillSeq=useRef(0),single=useRef(false);
 const accepting=useRef<{id:string;accept:()=>void}|null>(null);
 const scroll=useRef<HTMLElement>(null);
 const positions=useRef<Partial<Record<ViewId,number>>>({});
 const draftRef=useRef(draft),viewRef=useRef(view);
 const openedId=useRef<string|undefined>(undefined);
 useLayoutEffect(()=>{openedId.current=view==="job"?job?.head.id:undefined;},[view,job?.head.id]);
 const catalog=useRef(skills);
 useLayoutEffect(()=>{catalog.current=skills;},[skills]);
 const change=useCallback((d:Draft)=>{draftRef.current=d;setDraft(d);setMessage("");},[]);
 const checkPreference=useCallback(async(expected:FormatPreference,current:()=>boolean)=>{
   let warning=preferenceMessage;
   try{
     const ok=await api.checkPreference(expected,draftRef.current.skill_id);
     if(ok)return current();
   }catch(e){warning="无法核验项目偏好，请重新选择技能。"+String(e);}
   if(current()){
     change(invalidatePreference(draftRef.current));
     setMessage(warning);
   }
   return false;
 },[api,change]);
 useEffect(()=>{
   const expected=draft.preference;
   if(view!=="home"||!expected)return;
   let request=0;
   const recheck=()=>{
     const token=++request;
     void checkPreference(expected,()=>token===request&&viewRef.current==="home"&&draftRef.current.preference===expected);
   };
   recheck();
   window.addEventListener("focus",recheck);
   return()=>{request++;window.removeEventListener("focus",recheck);};
 },[view,draft.preference,checkPreference]);
 const active=useMemo(()=>skills.filter(s=>s.state==="active"),[skills]);
 const loadSkills=useCallback(async()=>{
    const n=++skillSeq.current;
    try{const result=await listTrialSkills();if(live.current&&n===skillSeq.current)setSkills(result);}
    catch(e){if(live.current&&n===skillSeq.current){setSkills([]);setError(String(e));}}
    finally{if(live.current&&n===skillSeq.current)setCatalogReady(true);}
 },[]);
 const refresh=useCallback(async()=>{
   const n=++historySeq.current;setLoading(true);
   try{
     const data=await api.history();
     if(live.current&&n===historySeq.current){
       setRows(previous=>{
         // 只保留这次仍获准读取的任务。同一任务不回退到较早的进度。
         const known=new Map(previous.map(h=>[h.id,h]));
         return data.map(h=>{
           const old=known.get(h.id);
           return old&&old.generation>h.generation?old:h;
         });
       });
       setHistoryError("");
     }
   }catch(e){
     if(live.current&&n===historySeq.current){setHistoryError(String(e));setRows([]);if(identity){setSkills([]);setJob(null);setError("企业授权需要复核。请在账号与设置中重新配对。");}}
   }finally{if(live.current&&n===historySeq.current)setLoading(false);}
 },[api,identity]);
 useEffect(()=>{
    live.current=true;void refresh();void loadSkills();
    const focus=()=>{void refresh();void loadSkills();};
    window.addEventListener("focus",focus);
    const timer=identity?setInterval(focus,60000):undefined;
    return()=>{live.current=false;navigation.current++;window.removeEventListener("focus",focus);clearInterval(timer);};
 },[loadSkills,refresh,identity]);
 useEffect(()=>{
   let active=true, timer:ReturnType<typeof setTimeout>|undefined;
   // 通知只使列表失效。工作区和最新代次仍由历史读取校验，紧邻的步骤合并刷新。
   const unlisten=listen("trial-history-changed",()=>{
     if(!active||timer!==undefined)return;
     timer=setTimeout(()=>{timer=undefined;if(active)void refresh();},65);
   }).catch(()=>{if(active)setHistoryError("实时通知暂不可用，可手动刷新今日任务。");});
   return()=>{active=false;clearTimeout(timer);void unlisten.then(fn=>fn?.()).catch(()=>{});};
 },[refresh]);
 useEffect(()=>{
   const pending=accepting.current;
   if(pending&&rows.some(h=>h.id===pending.id&&h.status==="preparing"))pending.accept();
 },[rows]);
 function navigate(v:ViewId){
   positions.current[viewRef.current]=scroll.current?.scrollTop??0;
   navigation.current++;viewRef.current=v;setView(v);setError("");setDropped([]);
   if(v!=="job")setBoard(false);
 }
 useLayoutEffect(()=>{if(scroll.current)scroll.current.scrollTop=positions.current[view]??0;},[view]);
 function openJob(id:string){
   const n=++navigation.current;
   setError("");
   api.job(id).then(result=>{
     if(!live.current||n!==navigation.current||result.head.id!==id)return;
     setJob(result);navigate("job");if(scroll.current)scroll.current.scrollTop=0;
     if(window.innerWidth<1120)setBoard(false);
   }).catch(e=>{if(live.current&&n===navigation.current)setError(String(e));});
 }
 const detailSeq=useRef(0);
 const applyJob=useCallback((next:Job)=>{
    setJob(old=>!old||old.head.id!==next.head.id||old.head.generation>next.head.generation?old:next);
 },[]);
 const reread=useCallback((id:string)=>{
    const request=++detailSeq.current,n=navigation.current;
    const valid=()=>live.current&&request===detailSeq.current&&n===navigation.current&&viewRef.current==="job";
    api.job(id).then(value=>{
      if(valid()&&value.head.id===id)applyJob(value);
    }).catch(e=>{
      if(valid()){setJob(old=>old?.head.id===id?null:old);setError(String(e));}
    });
 },[api,applyJob]);
 useEffect(()=>{
   if(view!=="job"||!job?.sha256)return;
   const id=job.head.id;
   const focus=()=>reread(id);
   window.addEventListener("focus",focus);
   return()=>window.removeEventListener("focus",focus);
 },[view,job?.head.id,job?.sha256,reread]);
 useEffect(()=>{
   if(!job||view!=="job")return;
   const id=job.head.id;
   const next=rows.find(r=>r.id===id);
   if(next&&(next.generation>job.head.generation||
     next.generation===job.head.generation&&(next.progress?.phase!==job.head.progress?.phase||next.status!==job.head.status)))reread(id);
   const poll=job.head.status==="preparing"||job.inference?.status==="pending";
   const timer=poll?setInterval(()=>{reread(id);void refresh();},1800):undefined;
   return()=>clearInterval(timer);
 },[view,job?.head.id,job?.head.generation,job?.head.status,job?.inference?.status,rows,refresh,reread]);
 useEffect(()=>{
   let active=true;
   const unsubs=[
     listen<Drop>("trial-drop",({payload})=>{
       if(!active)return;
       setOver(false);
       if(payload.error){setError(payload.error);return;}
       if(payload.scope!==scope||!payload.files?.length)return;
       if(viewRef.current==="job"){setDropped(payload.files);return;}
       try{const d=draftRef.current;change({...d,files:combined(d.files,payload.files)});if(viewRef.current!=="home")navigate("home");}
       catch(e){setError(String(e));}
     }),
     listen("tauri://drag-enter",()=>{if(active)setOver(true);}),
     listen("tauri://drag-leave",()=>{if(active)setOver(false);}),
     listen("tauri://drag-drop",()=>{if(active)setOver(false);}),
   ];
   return()=>{active=false;for(const unlisten of unsubs)void unlisten.then(fn=>fn()).catch(()=>{});};
 },[scope]);
 async function pick(){
   if(single.current)return;
   single.current=true;setMessage("");
   try{const next=await pickFiles();const d=draftRef.current;if(live.current&&next.length)change({...d,files:combined(d.files,next)});}
   catch(e){if(live.current)setMessage(String(e));}finally{single.current=false;}
 }
 async function submit(){
   if(single.current)return;
   const d=draftRef.current;
   const n=navigation.current;
   let choice=selectSkill(skills,d);
   if(choice.needsMatch||(d.preference&&choice.skill)){
     single.current=true;setSubmitBusy(true);setMessage("");
     const valid=()=>live.current&&n===navigation.current&&d===draftRef.current;
     try{
       if(d.preference){
         if(!await checkPreference(d.preference,valid)||!valid())return;
       }else{
         const match=await matchTrialSkills(d.title,d.options.project.trim());
         if(!valid())return;
         choice=selectSkill(skills,d,match);
       }
       if(catalog.current!==skills){setMessage("技能列表已更新，请重新确认后提交。");return;}
     }catch(e){if(valid())setMessage(String(e));return;}
     finally{single.current=false;if(live.current)setSubmitBusy(false);}
   }
   if(choice.error){setMessage(choice.error);return;}
   const skill=choice.skill;
   const title=d.title.trim()||titleFor(skill?.kind)||(d.files.length?"整理所选材料":"");
   if(!title)return;
   if(d.files.some(f=>f.expires_at<=Date.now())){setMessage("材料选择已过期，请移除后重新选择。");return;}
   if(d.useModel&&!port){setMessage("请在设置中指定本机模型端口。");return;}
   if(d.files.length&&!skill&&!d.useModel&&d.files.some(f=>f.name.toLowerCase().endsWith(".pdf"))){
     setMessage("PDF 当前只保留文件信息，无法从中提取办公内容。请使用表格、普通文档或现场图片。");return;
   }
   const id=newId();
   const payload=withSkill({...d,title},skill,d.preference);
   setSubmitBusy(true);single.current=true;setMessage("");
   // 一旦从历史读到这次创建已落库，便可查看、停止或继续提交第二单。
   // 旧单的异步返回不得再次释放新单的锁或跳转到先前页面。
   let released=false;
   const timer=setTimeout(()=>{if(live.current)void refresh();},500);
   const release=()=>{
      released=true;accepting.current=null;
      clearTimeout(timer);single.current=false;
      if(live.current)setSubmitBusy(false);
   };
   const accept=(result?:Job)=>{
      if(released||!live.current)return;
      release();
      if(draftRef.current===d){
        change(blankDraft());
        if(n===navigation.current){
          if(result){setJob(result);navigate("job");}
          else openJob(id);
        }
      }else{
        const latest=draftRef.current;
        change({...latest,files:latest.files.filter(f=>!d.files.some(old=>old.id===f.id))});
      }
   };
   accepting.current={id,accept};
   try{
      const result=await api.create(id,payload,port);
      if(!live.current)return;
      void refresh();
      accept(result);
   }catch(e){
      if(live.current){
        if(released){
          void refresh();
          if(openedId.current===id)setError("已记录的任务未能返回结果，请从今日任务核对。");
        }
        else{
          setMessage(String(e));
          // 复核与宿主领取文件之间也可能发生删除，不能靠解析错误文案判断。
          const expected=d.preference;
          if(expected&&draftRef.current.preference===expected){
            void checkPreference(expected,()=>live.current&&viewRef.current==="home"&&draftRef.current.preference===expected);
          }
        }
      }
   }finally{if(!released)release();}
 }
 function useCard(shown:TrialSkill){
    const project=shown.project||draftRef.current.options.project;
    const d=draftRef.current;
    const choice=selectSkill(active,withSkill({...d,options:{...d.options,project}},shown));
    if(!choice.skill){
       setError(choice.error||"该技能已变化，请重新选择来源和版本。");
       void loadSkills();
       return false;
    }
    onNew(project,shown.skill_id);
    return true;
 }
 function onNew(project:string,skillId?:string,preference?:FormatPreference){
    const d=draftRef.current;
    const keep=active.some(s=>s.skill_id===d.skill_id&&inProject(s,project));
    const selected=skillId?active.find(s=>s.skill_id===skillId&&inProject(s,project)):undefined;
    if(skillId&&!selected){setError("该技能已变化，请重新选择来源和版本。");return;}
    let next=d;
    if(skillId)next=withSkill(d,selected,preference);
    else if(d.preference&&(d.preference.project!==project||!keep))next=invalidatePreference(d);
    else if(!keep&&!d.preference_invalid)next=withSkill(d,undefined);
    change({...next,options:{...d.options,project}});navigate("home");
 }
 function changePort(p:number|null){
    setPort(p);
    try{if(p===null)localStorage.removeItem(modelKey);else localStorage.setItem(modelKey,String(p));}catch{setError("端口仅对本次会话生效。");}
    if(!p)change({...draftRef.current,useModel:false});
 }
 const projects={scope,onOpen:openJob,onNew};
 const recent=rows.find(r=>["awaiting","interrupted","preparing","review","publishing"].includes(r.status));
 return <div className={"shell view-"+view+(compact?" compact":"")+(board?" board-open":"")}>
   {!compact&&<Sidebar active={view} identity={identity} onSelect={navigate} onOpen={openJob} rows={rows} current={job?.head.id} collapse={()=>setCompact(true)}/>}
   <div className="stage">
     <PaperWaves/>
     <header className="stage-bar">
       {compact&&<button className="icon-btn" onClick={()=>setCompact(false)} aria-label="展开侧栏"><Icon name="sidebar"/></button>}
       {view==="job"&&<button className="link-btn" onClick={()=>navigate("home")}><Icon name="back" size={17}/>新任务</button>}
       <div className="grow"/>
       {!board&&<button className="board-toggle" onClick={()=>{setBoard(true);void refresh();}}><Icon name="timers" size={16}/>今日任务<Icon name="down" size={13}/></button>}
     </header>
     {error&&<div className="global-error" role="alert"><span>{error}</span><button aria-label="关闭提示" onClick={()=>setError("")}><Icon name="close" size={15}/></button></div>}
     <main ref={scroll} data-testid="main-scroll">
       {view==="home"&&<HomeView api={api} catalogReady={catalogReady} draft={draft} change={change} skills={skills} pick={pick} busy={submitBusy} port={port} submit={submit} recent={recent}
         settings={()=>navigate("settings")} manage={()=>navigate("skills")} managed={!!identity} error={setMessage} onOpen={openJob} message={message}/>}
       {view==="search"&&<SearchView {...projects}/>}
       {view==="projects"&&<ProjectsView {...projects}/>}
       {view==="skills"&&<SkillsView scope={scope} onUse={useCard} onChange={setSkills} copyWarnings={copyWarnings} managed={!!identity} offline={identity?.offline} isolated={identity?.isolated}/>}
       {view==="timers"&&<ScheduleView managed={!!identity} scope={scope} offline={!!identity?.offline}/>}
       {view==="settings"&&<SettingsView identity={identity} port={port} onPort={changePort} onIdentity={switchTo}/>}
       {view==="job"&&job&&<PreviewView key={job.head.id} api={api} job={job} port={port} managed={!!identity} offline={identity?.offline} skills={active} update={applyJob} refresh={refresh}
          revalidate={()=>reread(job.head.id)} onSettings={()=>navigate("settings")} dropped={dropped} onDropHandled={()=>setDropped([])}/>}
       {view==="job"&&!job&&<button className="soft-btn" onClick={()=>navigate(identity?"settings":"home")}>{identity?"核对账号与设备":"返回任务列表"}</button>}
     </main>
     {over&&<div className="drop-cover"><Icon name="projects" size={32}/>松开以添加本次材料</div>}
   </div>
   {board&&<TodayBoard rows={rows} refresh={refresh} loading={loading} onClose={()=>setBoard(false)} onOpen={openJob} error={historyError}/>}
 </div>;
}

export default function App(){
 const [identity,setIdentity]=useState<Identity|null|undefined>(undefined);
 const [error,setError]=useState("");
 const [warning,setWarning]=useState("");
 const [attempt,setAttempt]=useState(0);
 useEffect(()=>{let live=true;currentIdentity().then(v=>{if(live)setIdentity(v);}).catch(e=>{if(live)setError(String(e));});return()=>{live=false;};},[attempt]);
 useEffect(()=>{
    if(identity===undefined)return;
    let live=true,checking=false;
    let timer:number|undefined;
    const schedule=()=>{if(identity)timer=window.setTimeout(check,Math.min(60000,Math.max(100,identity.expires_at-Date.now())));};
    async function check(){
      if(checking||!live)return;
      checking=true;
      window.clearTimeout(timer);
      try{
        const actual=await currentIdentity();
        if(!live)return;
        if(actual?.scope===identity?.scope){schedule();return;}
        setWarning(actual?"":"企业会话已到期或失效，已回到本机工作区。请重新配对。");
        setIdentity(old=>old?.scope===identity?.scope?actual:old);
      }catch(e){
        if(live){setError(String(e));setIdentity(old=>old?.scope===identity?.scope?undefined:old);}
      }finally{checking=false;}
    }
    schedule();
    window.addEventListener("focus",check);
    return()=>{live=false;window.clearTimeout(timer);window.removeEventListener("focus",check);};
 },[identity]);
 if(identity===undefined)return <main className="start-state">{error?<><p>无法连接桌面工作区。请从完整的荣赫企业 Agent 应用打开。</p><button className="soft-btn" onClick={()=>{setError("");setAttempt(attempt+1);}}>重试</button></>:<p>正在打开工作区…</p>}</main>;
 return <Workbench key={identity?.scope??"local"} identity={identity} initialWarning={warning} switchTo={v=>{setWarning("");setIdentity(v);}}/>;
}
