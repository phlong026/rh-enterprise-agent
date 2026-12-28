// 只在宿主指定的隔离验收窗口中加载。所有操作通过产品控件执行，
// 自检不接收路径、企业凭据、外部文本或模型地址。
import {invoke} from "@tauri-apps/api/core";
import {titleFor} from "./lib/trial";

const byId=(id:string)=>document.querySelector<HTMLElement>('[data-testid="'+id+'"]');
const button=(label:string)=>Array.from(document.querySelectorAll<HTMLButtonElement>("button"))
  .find(b=>b.textContent?.trim()===label || b.getAttribute("aria-label")===label);

function waitFor<T>(read:()=>T|null|undefined|false,timeout=12000):Promise<NonNullable<T>>{
  return new Promise((resolve,reject)=>{
    const start=Date.now();
    const check=()=>{
      let current;
      try{current=read();}catch(error){reject(error);return;}
      if(current)return resolve(current);
      if(Date.now()-start>=timeout)return reject(Error("界面未就绪"));
      window.setTimeout(check,35);
    };
    check();
  });
}

async function click(get:()=>HTMLElement|null|undefined){
  const control=await waitFor(()=>{
    const node=get();
    return node&&!node.matches(":disabled")&&node.getClientRects().length>0?node:null;
  });
  control.scrollIntoView({block:"nearest"});
  control.click();
}
const test=(id:string)=>click(()=>byId(id));
const press=(label:string)=>click(()=>button(label));
const row=(prefix:string)=>document.querySelector<HTMLButtonElement>('[data-testid^="'+prefix+'-personal-"]');
const finish=(phase:number)=>invoke("trial_ui_check",{phase});

async function configureLoopback(){
  await press("账号与设置");
  const port=await waitFor(()=>document.querySelector<HTMLInputElement>(".settings input[type=number]"));
  if(port.value!=="18638")throw Error("未使用固定的本机验收端口");
  await press("保存模型端口");
  await waitFor(()=>document.body.textContent?.includes("当前端口 18638"));
  await test("nav-home");
}

async function sample(label:string,count:number,useModel:boolean,mark?:(step:number)=>void){
  mark?.(1);
  await press("试用样例");
  mark?.(2);
  await click(()=>Array.from(document.querySelectorAll<HTMLButtonElement>(".sample-menu > button"))
    .find(b=>b.querySelector("span")?.textContent===label));
  mark?.(3);
  await waitFor(()=>{
    if(byId("task-error")||document.querySelector(".global-error"))throw Error("未能载入试用样例");
    return document.querySelectorAll(".file-chip").length===count;
  });
  if(useModel){
    mark?.(4);
    const toggle=await waitFor(()=>button("本机模型"));
    if(toggle.getAttribute("aria-pressed")!=="false")throw Error("意外启用了模型");
    mark?.(5);
    await press("本机模型");
    await waitFor(()=>toggle.getAttribute("aria-pressed")==="true");
  }
}

function planning(panel:HTMLElement|null){
  const bar=panel?.querySelector("progress");
  return panel?.textContent?.includes("等待本机模型核对处理方案")&&bar?.max===3&&bar.value===0;
}

function detail(kind:"weekly"|"recon",state:string){
  if(document.querySelector(".receipt,.approval,.task-page [role=alert],.global-error")||byId("task-error"))
    throw Error("双任务验收出现写出或异常");
  if(document.querySelector(".task-heading h1")?.textContent!==titleFor(kind)||
    document.querySelector(".task-heading .phase")?.textContent!==state)return null;
  if(state==="处理中"&&(!planning(byId("task-progress"))||!button("停止任务")))return null;
  if(kind==="recon"&&(!byId("office-preview")?.querySelector('[aria-label="差异明细"]')||
    document.querySelector(".op-net")?.textContent!=="净差 -80.00 元"))return null;
  return byId("task-receipt")?.textContent;
}

function groups(overlapping:boolean){
  const working=byId("board-working")?.querySelectorAll("button");
  const review=byId("board-confirm")?.querySelectorAll("button");
  if(!working||!review||byId("board-done")?.querySelectorAll("button").length!==0||
    working.length!==(overlapping?1:0)||review.length!==1||
    review[0].querySelector(".board-title")?.textContent!==titleFor("recon"))return null;
  if(overlapping&&(!planning(working[0])||working[0].querySelector(".board-title")?.textContent!==titleFor("weekly")))return null;
  return overlapping?working[0]:review[0];
}

async function overlap(mark:(phase:number)=>void){
  mark(450);
  if(await finish(1450)!==true)throw Error("隔离观察器未准备好");
  await configureLoopback();
  mark(451);
  await sample("项目周报",3,true,n=>mark(460+n));
  mark(466);
  await test("send-task");
  mark(467);
  const first=await waitFor(()=>detail("weekly","处理中"),30000);
  mark(452);
  await test("nav-home");
  await sample("收款对账",2,false,n=>mark(470+n));
  mark(474);
  if(button("本机模型")?.getAttribute("aria-pressed")!=="false")throw Error("对账不应请求模型");
  await test("send-task");
  mark(475);
  const second=await waitFor(()=>detail("recon","待确认"),30000);
  if(first===second)throw Error("两次提交未创建独立任务");
  mark(453);
  await press("今日任务");
  await click(()=>groups(true));
  await waitFor(()=>detail("weekly","处理中")===first);
  await press("停止任务");
  await waitFor(()=>button("确认停止并保留历史"));
  if(!planning(byId("task-progress"))||await finish(1451)!==true)throw Error("确认前未同时保留两个任务");
  mark(454);
  await press("确认停止并保留历史");
  await waitFor(()=>detail("weekly","已取消")===first);
  if(byId("task-progress")||button("另存为"))throw Error("停止后仍可执行");
  if(!byId("board-confirm"))await press("今日任务");
  await click(()=>groups(false));
  await waitFor(()=>detail("recon","待确认")===second);
  // 端点已观察到原连接主动断开后，再从真实任务列表重新打开同一份草稿。
  mark(455);
  if(await finish(1452)!==true||detail("recon","待确认")!==second)throw Error("旧任务覆盖了当前草稿");
  await test("nav-home");
  await press("今日任务");
  await click(()=>groups(false));
  await waitFor(()=>detail("recon","待确认")===second);
  if(document.querySelectorAll(".rail-recent button").length!==2)throw Error("历史任务数量不符");
}

export async function verifyDesktop(){
  let phase=2;
  try{
    await waitFor(()=>byId("task-input"));
    if(!document.body.textContent?.includes("有什么工作，交给我。"))throw Error("未显示中文工作台");
    if(await finish(7)===true){
      await overlap(next=>{phase=next;});
      await finish(1);
      return;
    }
    const useModel=await invoke<boolean>("trial_ui_check",{phase:5})===true;
    if(useModel){
      phase=6;
      await configureLoopback();
    }
    const jobs=[["weekly","项目周报",3],["recon","收款对账",2],["minutes","会议纪要",1]] as const;
    for(const [index,[kind,label,count]] of jobs.entries()){
      const base=(index+1)*100;
      phase=base;
      await finish(1000+phase);
      await test("nav-skills");
      await test("tab-personal");
      phase=base+1;
      await test("bundled-skills");
      await test("sample-skill-"+kind);
      phase=base+2;
      await test("confirm-install");
      const activation=await waitFor(()=>row("activate"));
      const id=activation.dataset.testid?.slice("activate-".length);
      if(!id)throw Error("未取得技能标识");
      phase=base+3;
      await test("activate-"+id);
      await test("use-"+id);
      phase=base+4;
      await sample(label,count,useModel);
      phase=base+5;
      await finish(1000+phase);
      await test("send-task");
      const preview=await waitFor(()=>{
        const node=byId("office-preview");
        if(node)return node;
        if(byId("task-error")){phase=base+20;throw Error("任务提交失败");}
        if(document.querySelector(".task-page [role=alert]")){phase=base+21;throw Error("任务处理失败");}
        return null;
      },useModel?95000:30000);
      if(preview.querySelector(".op-empty"))throw Error("没有结构化预览");
      phase=base+6;
      if(kind==="weekly"){
        for(let page=2;page<=6;page++){
          const old=preview.querySelector("article");
          await press("下一页");
          await waitFor(()=>preview.querySelector("article")!==old);
          if(page===2&&!preview.textContent?.includes("74%"))throw Error("实际完成率不同");
          if(page===4)await waitFor(()=>{
            const images=Array.from(preview.querySelectorAll("img"));
            return images.length===2&&images.every(photo=>photo.complete&&photo.naturalWidth>0);
          });
          if(page===5&&!preview.textContent?.includes("现场复核"))throw Error("模板未应用");
        }
      }else if(kind==="recon"){
        await waitFor(()=>preview.querySelector('[aria-label="差异明细"]'));
      }else if(preview.querySelectorAll(".op-action").length!==2)throw Error("行动项数量不同");
      if(useModel){
        phase=base+30;
        await press("生成复核建议");
        await waitFor(()=>document.querySelector(".model-review .row strong"));
        await press("确认发送以上数字");
        phase=base+31;
        await waitFor(()=>{
          if(document.querySelector(".model-review .warning,.task-page [role=alert]"))throw Error("模型复核未完成");
          return document.querySelector(".model-review .advice")?.textContent?.trim();
        },95000);
      }
      phase=base+7;
      if(button("另存为")||button("保存到本机成果目录"))throw Error("清单未确认时允许另存");
      const boxes=await waitFor(()=>{
        const items=Array.from(document.querySelectorAll<HTMLInputElement>(".workflow-items input[type=checkbox]:enabled"));
        return items.length===2?items:null;
      });
      for(const box of boxes){
        if(box.checked)throw Error("默认勾选了检查项");
        box.click();
        await waitFor(()=>box.checked);
      }
      phase=base+8;
      await press("确认以上检查项");
      await press("保存到本机成果目录");
      phase=base+9;
      await press("确认另存");
      await waitFor(()=>document.querySelector(".receipt h2")?.textContent==="成果已另存");
      phase=base+10;
      await finish(1000+phase);
      await press("核对成果");
      await waitFor(()=>document.body.textContent?.includes("成果与原回执匹配。"));
      await test("nav-home");
    }
    phase=390;
    await waitFor(()=>document.querySelectorAll(".rail-recent button").length===3);
    for(let index=0;index<3;index++){
      await click(()=>document.querySelectorAll<HTMLButtonElement>(".rail-recent button")[index]);
      await waitFor(()=>document.querySelector(".receipt h2")?.textContent==="成果已另存");
      await press("核对成果");
      await waitFor(()=>document.body.textContent?.includes("成果与原回执匹配。"));
      await test("nav-home");
      await waitFor(()=>byId("task-input"));
    }
    phase=400;
    await finish(1000+phase);
    await finish(1);
  }catch{
    await finish(phase);
  }
}
