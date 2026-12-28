import {useState} from "react";
import type {WorkflowBatch} from "../lib/trial";
import "./WorkflowReview.css";

type Props={
  batch:WorkflowBatch;
  editable:boolean;
  busy:boolean;
  acknowledge:()=>void;
};

export function WorkflowChecklist({batch,editable,busy,acknowledge}:Props){
 const {checklist,confirmed}=batch;
 const [marked,setMarked]=useState(()=>checklist.map(()=>false));
 const count=confirmed?checklist.length:marked.filter(Boolean).length;
 const active=editable&&!confirmed;
 if(!checklist.length)return null;
 return <section className="paper workflow-checklist" aria-label="技能检查清单">
   <div className="row">
    <h2>技能检查清单</h2>
    <div className="grow"/>
    <small className={confirmed?"success":""}>
      {confirmed?"本版已确认":active?"已勾选 "+count+" / "+checklist.length:"本版未确认"}
    </small>
   </div>
   {active&&<p>请对照原件逐项核实。确认后才能另存本版草稿。</p>}
   <div className="workflow-items">
    {checklist.map((text,i)=><label key={i}>
      <input type="checkbox" checked={confirmed||(active&&marked[i])} disabled={!active||busy}
        onChange={e=>{const checked=e.target.checked;setMarked(prev=>prev.map((value,n)=>n===i?checked:value));}}/>
      <span>{text}</span>
    </label>)}
   </div>
   {active&&<div className="row end"><button className="dark-btn" disabled={busy||count!==checklist.length}
     onClick={acknowledge}>确认以上检查项</button></div>}
 </section>;
}

export function WorkflowReceipts({batch}:{batch:WorkflowBatch}){
 return <section className="workflow-receipts" aria-label="分步回执">
   <div className="facts"><span>批次摘要</span><code>{batch.digest}</code></div>
   {batch.rejected&&<p className="form-error">批次未通过预审 · {batch.rejected}</p>}
   <ol>{batch.actions.map((action,index)=>{
     const done=batch.completed[index];
     return <li key={index}>
       <span>第 {index+1} 步</span>
       <div>{done?.label??action}
         {done?<code>{done.receipt}</code>:<small>尚无回执</small>}
       </div>
     </li>;
   })}</ol>
 </section>;
}
