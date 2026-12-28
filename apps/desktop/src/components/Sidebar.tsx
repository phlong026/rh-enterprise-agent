import {Icon,BrandMark} from "./Icon";
import type {Header,Identity} from "../lib/trial";
export const NAV_ITEMS=[
  ["home","新任务"],["search","搜索"],["projects","项目"],["skills","本地技能"],["timers","定时任务"],
] as const;
export type ViewId=typeof NAV_ITEMS[number][0]|"settings"|"job";
type Props={active:ViewId;identity:Identity|null;onSelect:(id:ViewId)=>void;onOpen:(id:string)=>void;rows:Header[];current?:string;collapse:()=>void};
export default function Sidebar({active,identity,onSelect,onOpen,rows,current,collapse}:Props){
 return <aside className="rail">
    <div className="rail-brand"><button onClick={()=>onSelect("home")}><BrandMark/><strong>荣赫智能</strong></button><button className="icon-btn" aria-label="收起侧栏" onClick={collapse}><Icon name="sidebar" size={16}/></button></div>
    <nav aria-label="主导航">
      {NAV_ITEMS.map(([id,label])=><button key={id} data-testid={"nav-"+id} aria-current={active===id?"page":undefined} onClick={()=>onSelect(id)}><Icon name={id}/>{label}</button>)}
    </nav>
    {rows.length>0&&<section className="rail-recent"><h2>最近</h2>
      {rows.slice(0,18).map(h=><button key={h.id} aria-current={active==="job"&&current===h.id?"page":undefined} title={h.title} onClick={()=>onOpen(h.id)}>{h.title}</button>)}
    </section>}
    <button className="rail-user" aria-label="账号与设置" onClick={()=>onSelect("settings")} aria-current={active==="settings"?"page":undefined}>
      <span className="portrait"><Icon name="user" size={17}/></span><span>{identity?.offline?"离线 · ":""}{identity?.subject??"本机用户"}</span>
      <Icon name="settings" size={17}/>
    </button>
  </aside>;
}
