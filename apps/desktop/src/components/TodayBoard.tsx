import {Icon} from "./Icon";
import TaskProgress,{activeProgress,displayPhase} from "./TaskProgress";
import {phases,type Header,type Phase} from "../lib/trial";
type Props={rows:Header[];onOpen:(id:string)=>void;onClose:()=>void;refresh:()=>void;loading:boolean;error:string};
const sections:[string,string,Phase[]][]=[
 ["confirm","待确认",["review","publishing","awaiting","interrupted"]],["working","处理中",["preparing"]],["done","已完成",["done"]]
];
export default function TodayBoard({rows,onOpen,onClose,refresh,loading,error}:Props){
 const date=new Date().toDateString();
 const today=rows.filter(row=>new Date(row.updated_at).toDateString()===date);
 return <aside className="board" aria-label="今日任务">
   <header><Icon name="timers"/><h2>今日任务</h2><button className="icon-btn" onClick={refresh} disabled={loading} aria-label="刷新今日任务"><Icon name="refresh" size={15}/></button><button className="icon-btn" onClick={onClose} aria-label="收起今日任务"><Icon name="right" size={15}/></button></header>
   {error&&<p className="form-error" role="alert">{error}</p>}
   {sections.map(([key,title,statuses])=>{
     const list=today.filter(h=>statuses.includes(displayPhase(h)));
     return <section key={key} data-testid={"board-"+key} className={"group-"+key}>
       <h3><i/>{title}<span>{list.length}</span></h3>
       {list.map(h=>{
         const progress=activeProgress(h);
         return <button key={h.id} onClick={()=>onOpen(h.id)}>
           <span className="board-task">
             <span className="board-title">{h.title}</span>
             {progress&&<TaskProgress progress={progress} compact/>}
           </span>
           {(h.status==="publishing"||h.status==="awaiting"||h.status==="interrupted")&&<small>{phases[h.status]}</small>}
           {h.fee_pending&&displayPhase(h)==="review"&&<small>费用待核对</small>}
           <Icon name="right" size={13}/>
         </button>;
       })}
       {!list.length&&<p>暂无任务</p>}
     </section>;
   })}
 </aside>;
}
