// 只在 --trial-ui-smoke 的隔离窗口中加载。所有操作通过产品控件执行，
// 自检不接收路径、企业凭据、外部文本或模型地址。--trial-ui-model 只测固定的本机端口。
import {invoke} from "@tauri-apps/api/core";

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

export async function verifyDesktop(){
  let phase=2;
  try{
    await waitFor(()=>byId("task-input"));
    if(!document.body.textContent?.includes("有什么工作，交给我。"))throw Error("未显示中文工作台");
    const useModel=await invoke<boolean>("trial_ui_check",{phase:5})===true;
    if(useModel){
      phase=6;
      await press("账号与设置");
      const port=await waitFor(()=>document.querySelector<HTMLInputElement>(".settings input[type=number]"));
      if(port.value!=="18638")throw Error("未使用固定的本机验收端口");
      await press("保存模型端口");
      await waitFor(()=>document.body.textContent?.includes("当前端口 18638"));
      await test("nav-home");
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
      await press("试用样例");
      await click(()=>Array.from(document.querySelectorAll<HTMLButtonElement>(".sample-menu > button"))
        .find(b=>b.querySelector("span")?.textContent===label));
      await waitFor(()=>document.querySelectorAll(".file-chip").length===count);
      if(useModel){
        const toggle=await waitFor(()=>button("本机模型"));
        if(toggle.getAttribute("aria-pressed")!=="false")throw Error("意外启用了模型");
        await press("本机模型");
        await waitFor(()=>toggle.getAttribute("aria-pressed")==="true");
      }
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
