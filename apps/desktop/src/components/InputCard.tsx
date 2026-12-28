import {useEffect,useLayoutEffect,useMemo,useRef,useState,type KeyboardEvent} from "react";
import {inProject,matchTrialSkills,type TrialSkill,type SkillKind,type TrialSkillMatch} from "../lib/skillRuntime";
import {currentScores,invalidatePreference,preferenceMessage,selectSkill,visibleSkills,withSkill} from "../lib/skillSelection";
import {blankDraft,byteText,descFor,titleFor,type Attachment,type Draft,type OfficeOptions,type TrialApi} from "../lib/trial";
import {Icon} from "./Icon";

const examples=[
 ["A","收款对账","两份表格 · 核对净差","recon"],
 ["B","重复单号","核对异常，保留待复核组","recon"],
 ["C","项目周报","进度表与现场照片 · 六页演示稿","weekly"],
 ["D","会议纪要","会议记录 · 提取决议和行动项","minutes"]
] as const;
type DraftProps={draft:Draft;change:(d:Draft)=>void;skills:TrialSkill[];port:number|null;pick:()=>void;busy:boolean};
type Props=DraftProps & {catalogReady?:boolean;api:TrialApi;submit:()=>void;error:(e:string)=>void;settings:()=>void;manage:()=>void;managed:boolean};

export function FileChips({items,remove,move}:{items:Attachment[];remove:(id:string)=>void;move?:(n:number)=>void}){
 if(!items.length)return null;
 return <div className="file-chips">{items.map((f,n)=><div className="file-chip" key={f.id} data-testid={"file-chip-"+f.id} title={f.name+"　"+byteText(f.size)+"　只读"}>
    <Icon name="file" size={16}/><span>{f.name}</span>
    {n>0&&move&&<button type="button" onClick={()=>move(n)} title="前移一位" aria-label={"前移 "+f.name}><Icon name="left" size={13}/></button>}
    <button type="button" onClick={()=>remove(f.id)} aria-label={"移除 "+f.name}><Icon name="close" size={14}/></button></div>)}
 </div>;
}

export function Attachments({draft,change}:{draft:Draft;change:(v:Draft)=>void}){
 return <FileChips items={draft.files} remove={id=>change({...draft,files:draft.files.filter(f=>f.id!==id)})}
   move={n=>{const files=draft.files.slice();[files[n-1],files[n]]=[files[n],files[n-1]];change({...draft,files});}}/>;
}

export function OfficeFields({kind,options:o,update,page}:{kind?:SkillKind;options:OfficeOptions;update:(o:OfficeOptions)=>void;page?:number}){
 function text(key:"title"|"project"|"period",label:string,placeholder:string,max:number){
  return <label>{label}<input value={o[key]} maxLength={max} placeholder={placeholder} onChange={e=>update({...o,[key]:e.target.value})}/></label>;
 }
 function pct(key:"previous_pct"|"planned_pct",label:string){
  return <label>{label}<input type="number" min="0" max="100" step="1" placeholder="%" value={o[key]??""} onChange={e=>update({...o,[key]:e.target.value===""?null:Number(e.target.value)})}/></label>;
 }
 function onPage(key:"page_notes"|"page_titles",value:string){
   const list=Array.from({length:6},(_,i)=>o[key][i]??"");list[(page??1)-1]=value;update({...o,[key]:list});
 }
 return <div className="office-fields">
   {text("project","项目",kind==="weekly"?"可从表头读取":"选填，方便以后查找",kind==="weekly"?26:80)}
   {kind==="minutes"&&text("title","会议标题","可从原文提取",80)}
   {kind==="weekly"&&<>
     {text("period","报告周期","如 2026 年第 52 周",28)}
     {pct("previous_pct","上期完成率（%）")}{pct("planned_pct","计划完成率（%）")}
     <label className="full">下周安排<textarea rows={2} maxLength={160} value={o.next_week} placeholder="每行一项，可从表头读取" onChange={e=>update({...o,next_week:e.target.value})}/></label>
     {page!==undefined&&<>
       <label className="full">第 {page} 页标题<input maxLength={24} placeholder="留空沿用原题" value={o.page_titles[page-1]??""} onChange={e=>onPage("page_titles",e.target.value)}/></label>
       <label className="full">第 {page} 页补充说明<input maxLength={64} value={o.page_notes[page-1]??""} placeholder="放入本页及讲稿" onChange={e=>onPage("page_notes",e.target.value)}/></label>
     </>}
   </>}
 </div>;
}

export function InputCard({draft:d,change,skills,port,pick,busy,catalogReady=true,api,submit,error,settings,manage,managed}:Props){
 const composing=useRef(false);
 const [menu,setMenu]=useState<"samples"|"skills"|"options"|null>(null);
 const [params,setParams]=useState(false);
 const query=useMemo(()=>({title:d.title,project:d.options.project.trim(),id:d.skill_id,skills}),
   [d.title,d.options.project,d.skill_id,skills]);
 const [suggested,setSuggested]=useState<{query:typeof query;result:TrialSkillMatch}>();
 const [loading,setLoading]=useState(false);
 const match=suggested?.query===query?suggested.result:undefined;
 const selection=selectSkill(skills,d,match);
 const current=selection.skill;
 const input=useRef<HTMLTextAreaElement>(null);
 const root=useRef<HTMLDivElement>(null);
 const latest=useRef({d,skills});
 useLayoutEffect(()=>{latest.current={d,skills};},[d,skills]);
 useLayoutEffect(()=>{
   const box=root.current?.querySelector<HTMLElement>(".compose-box");
   const panel=box?.querySelector<HTMLElement>(".menu");
   if(!box||!panel)return;
   const position=()=>{
     const bounds=box.getBoundingClientRect();
     const bottom=window.innerHeight-bounds.bottom-12;
     const above=bounds.bottom-74;
     const up=bottom<Math.min(panel.scrollHeight+2,310)&&above>bottom;
     panel.classList.toggle("menu-up",up);
     panel.style.maxHeight=Math.max(90,Math.min(310,up?above:bottom))+"px";
   };
   position();
   window.addEventListener("resize",position);
   window.addEventListener("scroll",position,true);
   panel.addEventListener("toggle",position,true);
   return()=>{
     window.removeEventListener("resize",position);
     window.removeEventListener("scroll",position,true);
     panel.removeEventListener("toggle",position,true);
   };
 },[menu,params,d.files.length]);
 useEffect(()=>{
   const outside=(e:PointerEvent)=>{if(!root.current?.contains(e.target as Node))setMenu(null);};
   const escape=(e:globalThis.KeyboardEvent)=>{if(e.key==="Escape")setMenu(null);};
   document.addEventListener("pointerdown",outside);document.addEventListener("keydown",escape);
   return()=>{document.removeEventListener("pointerdown",outside);document.removeEventListener("keydown",escape);};
 },[]);
 useEffect(()=>{
   if(!query.title.trim()||query.id||busy)return;
   let live=true;
   const timer=setTimeout(()=>{
     matchTrialSkills(query.title,query.project)
       .then(result=>{if(live)setSuggested({query,result});})
       .catch(()=>{if(live)setSuggested(undefined);});
   },230);
   return()=>{live=false;clearTimeout(timer);};
 },[query,busy]);
 const keyDown=(e:KeyboardEvent<HTMLTextAreaElement>)=>{
   if(e.key!=="Enter"||e.shiftKey||e.nativeEvent.isComposing||e.nativeEvent.keyCode===229||composing.current)return;
   e.preventDefault();if(!busy&&!loading)submit();
 };
 const show=(next:typeof menu)=>setMenu(menu===next?null:next);
 async function chooseExample(id:string,kind:SkillKind){
   if(!catalogReady||loading||busy)return;
   setLoading(true);error("");
   try{
     const project=kind==="weekly"?"云栖庭院":"试用样例";
     if(d.preference_invalid)throw Error(preferenceMessage);
     if(d.preference&&d.preference.project!==project)throw Error("样例属于其他项目，请先手动选择技能或切换为自动匹配。");
     if(d.skill_id&&!current)throw Error(selection.error??"所选技能未生效，请重新选择。");
     const selected=d.skill_id&&current?.kind===kind?current:undefined;
     if(selected&&!inProject(selected,project))throw Error("所选技能限定了其他项目，请选择通用技能试用。");
     const resolve=(catalog:TrialSkill[])=>{
       const visible=visibleSkills(catalog,project);
       const candidates=visible.filter(s=>s.kind===kind);
       const skill=selected?candidates.find(s=>s.skill_id===selected.skill_id):
          candidates.find(s=>s.source==="builtin")??candidates[0];
       if(!skill)throw Error("当前身份没有可用的对应技能。");
       if(!selected&&(visible.some(s=>s!==skill&&s.name===skill.name)||(skill.source!=="builtin"&&candidates.length>1))){
         throw Error("有多个对应技能，请先在本地技能中选择来源和版本。");
       }
       return skill;
     };
     const skill=resolve(skills);
     const files=await api.sample(id);
     if(!root.current||latest.current.d!==d)return;
     const draft=withSkill(blankDraft(),skill,selected?d.preference:undefined);
     draft.files=files;draft.title=titleFor(kind);draft.useModel=d.useModel;
     draft.options.project=project;
     if(latest.current.skills!==skills){
       // 聚焦会重读目录。核对样例的候选、版本与回执，不能仅比较数组地址。
       const fresh=latest.current.skills;
       const checked=selectSkill(fresh,draft).skill;
       if(!checked||checked.source!==skill.source||checked.name!==skill.name||resolve(fresh)!==checked){
         throw Error("技能变更");
       }
     }
     if(kind==="weekly")Object.assign(draft.options,{project:"云栖庭院",period:"2026 年第 52 周",previous_pct:60,planned_pct:79,next_week:"完成庭院铺装，复核装饰工程质量"});
     change(draft);setMenu(null);setParams(kind==="weekly");input.current?.focus();
   }catch(e){
     if(root.current&&latest.current.d===d){
       error(latest.current.skills!==skills?"技能列表已更新，请核对版本后重新选择样例。":String(e));
       setMenu(null);
     }
   }finally{if(root.current)setLoading(false);}
 }
 const sorted=visibleSkills(skills,d.options.project);
 const scores=currentScores(sorted,match);
 sorted.sort((a,b)=>(scores.get(b.skill_id)?.score??0)-(scores.get(a.skill_id)?.score??0));
 const noTask=!d.title.trim()&&!current&&!d.files.length;
 return <div className="compose" ref={root}>
   <div className="compose-box">
     <textarea autoFocus aria-label="任务描述" data-testid="task-input" ref={input} maxLength={2000} rows={2} placeholder="描述任务，或将文件拖到这里"
        value={d.title} onChange={e=>change({...d,title:e.target.value})} onCompositionStart={()=>{composing.current=true;}} onCompositionEnd={()=>{composing.current=false;}} onKeyDown={keyDown}/>
     <Attachments draft={d} change={change}/>
     {current&&<div className="file-hint">{descFor(current.kind)}
       {current.kind==="recon"&&d.files.length===2&&<button className="link-btn" onClick={()=>change({...d,files:[d.files[1],d.files[0]]})}><Icon name="swap" size={13}/>交换顺序</button>}
     </div>}
     {(params||!!current?.project||d.files.length>0&&current?.kind==="weekly")&&<OfficeFields options={d.options} kind={current?.kind} update={options=>{
       setParams(true);
       const next={...d,options};
       const moved=d.skill_id&&options.project.trim()!==d.options.project.trim();
       const clear=moved&&!skills.some(s=>s.skill_id===d.skill_id&&s.state==="active"&&inProject(s,options.project));
       change(moved&&d.preference?invalidatePreference(next):clear?withSkill(next,undefined):next);
     }}/>}
     <div className="toolbar">
       <button className="icon-btn" title="更多选项" aria-label="更多选项" aria-expanded={menu==="options"} onClick={()=>show("options")}><Icon name="plus" size={20}/></button>
       <button type="button" data-testid="pick-files" disabled={busy||loading} onClick={()=>{setMenu(null);pick();}}><Icon name="projects"/>本机文件</button>
       <span className="bar"/>
       <button className="tool-skill" data-testid="task-skill" onClick={()=>show("skills")} aria-expanded={menu==="skills"} title={selection.error??(d.preference?"按项目偏好选用 · "+d.preference.project:undefined)}>
         <Icon name="skills"/><span>{current?.name??selection.displayName??"本地技能"}</span>
         {d.preference&&current&&<small>按偏好</small>}
         {d.skill_id&&d.skill_version&&<small>{selection.error?"原选 ":""}v{d.skill_version}</small>}
         {selection.needsMatch&&<small>待匹配</small>}{selection.error&&<small>请选择</small>}<Icon name="down" size={13}/>
       </button>
       <div className="grow"/>
       {port!==null&&!managed&&<button className={"model-option"+(d.useModel?" selected":"")} onClick={()=>change({...d,useModel:!d.useModel})} aria-pressed={d.useModel} title="只发送文件类型数量，人工核对后再调用数字复核"><Icon name="model" size={16}/>本机模型</button>}
       <button type="button" className="send" aria-label="提交任务" title="提交任务 · Enter" data-testid="send-task" disabled={noTask||busy||loading} onClick={submit}><Icon name="send" size={20}/></button>
     </div>
     {menu==="skills"&&<div className="menu skill-menu"><strong>选择已生效的技能</strong>
       {sorted.map(s=><button key={s.skill_id} aria-pressed={!!d.skill_id&&current===s}
         onClick={()=>{change(withSkill(d,s));setMenu(null);input.current?.focus();}}>
        <span>{s.name}</span><small>{s.source==="builtin"?"内置":s.source==="personal"?"个人":"企业"} · {s.version}</small>{d.skill_id&&current===s&&<Icon name="check" size={16}/>}
       </button>)}
       <button onClick={()=>{change(withSkill(d,undefined));setMenu(null);}}>自动匹配</button>
       <button className="menu-footer" onClick={manage}>管理本地技能<Icon name="right" size={14}/></button>
     </div>}
     {menu==="options"&&<div className="menu options-menu">
       <button onClick={()=>{setParams(!params);setMenu(null);}}>{params?"收起项目与参数":"填写项目与参数"}</button>
       <button disabled={!catalogReady} onClick={()=>show("samples")}>选择试用样例</button>
       <button onClick={settings}>模型与账号设置</button>
       <button onClick={()=>{change(blankDraft());setMenu(null);setParams(false);}}>清空输入</button>
     </div>}
     {menu==="samples"&&<div className="menu sample-menu">
       <strong>选择样例填入任务</strong><p>合成材料，会替换当前输入和附件。</p>
       {examples.map(([id,name,hint,kind])=><button key={id} disabled={loading||busy} onClick={()=>chooseExample(id,kind)}><span>{name}</span><small>{hint}</small></button>)}
       <details><summary>异常表格测试</summary>{["缺金额列","混合币种","空单据号","金额精度","无效日期"].map((t,i)=><button key={t} onClick={()=>chooseExample("E"+(i+1),"recon")}>{t}</button>)}</details>
     </div>}
   </div>
   <div className="compose-after">
    <button aria-label="试用样例" disabled={!catalogReady} aria-expanded={menu==="samples"} onClick={()=>show("samples")}><Icon name="example" size={15}/>{catalogReady?"试用样例":"正在读取技能…"}<Icon name="down" size={13}/></button>
    {d.useModel&&port!==null?<span className="small-hint">仅将文件类型数量发给本机模型</span>:d.files.length>0?<span className="small-hint">原件只读 · 提交后先生成草稿</span>:null}
    {busy&&<span role="status">正在处理…</span>}
   </div>
 </div>;
}
