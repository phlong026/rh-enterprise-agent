import {useEffect,useState} from "react";
import {pair,workspace,logout,timeText,type Pairing,type Identity} from "../lib/trial";
type Props={identity:Identity|null;port:number|null;onPort:(port:number|null)=>void;onIdentity:(value:Identity|null)=>void};
export default function SettingsView({identity,port,onPort,onIdentity}:Props){
 const [number,setNumber]=useState(String(port??18638));
 const [json,setJson]=useState("");
 const [message,setMessage]=useState("");
 const [error,setError]=useState("");
 const [root,setRoot]=useState("");
 const [busy,setBusy]=useState(false);
 const [exit,setExit]=useState(false);
 useEffect(()=>{let current=true;workspace().then(v=>{if(current)setRoot(v.data_root);}).catch(e=>{if(current)setError(String(e));});return()=>{current=false;};},[identity]);
 function save(){
    const value=Number(number);setMessage("");
    if(!Number.isInteger(value)||value<1024||value>65535){setError("请输入 1024 至 65535 之间的本机端口。");return;}
    setError("");onPort(value);setMessage("端口已保存。每次调用前仍需在任务中选择模型。");
 }
 async function connect(){
    if(busy)return;
    setError("");setMessage("");setBusy(true);
    try{
      let info:Pairing;
      try{info=JSON.parse(json) as Pairing;}catch{throw Error("请粘贴由内部管理台复制的完整配对信息。");}
      if(!info || ![info.tenant_id,info.subject,info.device_id,info.pairing_code,info.public_key_hex].every(x=>typeof x==="string"&&x.trim()))throw Error("请检查配对码、公钥、企业、账号和设备。");
      const result=await pair(info);setJson("");onIdentity(result);
    }catch(e){setError(String(e));}finally{setBusy(false);}
 }
 async function disconnect(){
    if(busy)return;setBusy(true);
    try{await logout();}
    catch(e){window.alert(String(e));}
    finally{setBusy(false);setJson("");onIdentity(null);}
 }
 return <section className="settings page-width">
    <h1 data-testid="view-title">账号与设置</h1>
    <div className="paper settings-block">
       <h2>{identity?"企业工作区":"本机工作区"}</h2>
       {identity?<><p>{identity.tenant_id} · {identity.subject} · {identity.role}</p>
        <p>设备 {identity.device_id}　会话有效至 {timeText(identity.expires_at)}</p>
        <p>企业服务 127.0.0.1:{identity.port}　模型由企业管理台指定。仅在复核时发送获准的数字汇总。</p>
        {!exit?<button className="soft-btn" onClick={()=>setExit(true)}>退出企业</button>:
        <div role="alertdialog" aria-label="退出企业"><p>本机将清除当前会话、临时选择和未提交的输入。企业任务保留在独立工作区。</p>
        <div className="row"><button className="dark-btn" disabled={busy} onClick={disconnect}>确认退出</button><button className="soft-btn" onClick={()=>setExit(false)}>取消</button></div></div>}</>:
        <><p>当前可用本机文件、技能和离线办公。原件只读，每次另存都要确认。</p>
          <div className="line-rule"/><h2>本机模型</h2>
          <p>使用已启动的本机兼容服务。程序仅连接 127.0.0.1，使用默认模型。未启用也可以生成三类办公文件。</p>
          <div className="row"><label>模型端口 <input type="number" min="1024" max="65535" value={number} onChange={e=>setNumber(e.target.value)}/></label>
            <button className="dark-btn" onClick={save}>保存模型端口</button>
            {port!==null&&<button className="soft-btn" onClick={()=>{onPort(null);setMessage("已切换到本地规则。");setError("");}}>关闭模型</button>}
          </div>
          <p>{port?"当前端口 "+port+" · 仅手动调用":"当前使用本地规则"}</p>
          <div className="line-rule"/><h2>配对企业服务</h2>
          <p>粘贴本机管理台签发的一次性配对信息。企业工作区的文件、技能和任务单独保存。退出或重启后需要重新配对。</p>
          <label className="stack">配对信息<input type="password" autoComplete="off" placeholder="粘贴配对 JSON" value={json} onChange={e=>setJson(e.target.value)}/></label>
          <button className="soft-btn" onClick={connect} disabled={busy||!json.trim()}>连接企业服务</button>
        </>}
       {error&&<p role="alert" className="form-error">{error}</p>}
       {message&&<p role="status" className="success">{message}</p>}
    </div>
    <div className="paper settings-block"><h2>数据与版本</h2><p className="path">{root||"正在核对工作目录…"}</p><p>荣赫企业 Agent　0.1.0 · 内部试用</p></div>
 </section>;
}
