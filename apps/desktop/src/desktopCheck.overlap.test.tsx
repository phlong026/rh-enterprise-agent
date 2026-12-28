import {afterEach,expect,it,vi} from "vitest";
import {StrictMode} from "react";
import {render,screen,waitFor} from "@testing-library/react";
import {invoke} from "@tauri-apps/api/core";
import App from "./App";
import {verifyDesktop} from "./desktopCheck";
import {blankOptions,type Header} from "./lib/trial";

vi.mock("@tauri-apps/api/core",()=>({invoke:vi.fn()}));
vi.mock("@tauri-apps/api/event",()=>({listen:vi.fn(async()=>()=>{})}));

afterEach(()=>{
  vi.restoreAllMocks();vi.clearAllMocks();
  Reflect.deleteProperty(HTMLElement.prototype,"scrollIntoView");
  localStorage.clear();
});

const skills=["weekly","recon"].map(kind=>({skill_id:"builtin-"+kind,kind,name:kind,source:"builtin",version:"1",state:"active"}));
const group={store:"样例",date:"2026-12-28",doc_no:"001",flow_cents:1000,ledger_cents:9000,
  diff_cents:-8000,status:"amount_diff",flow_rows:[2],ledger_rows:[2]};

async function exercise(ready:boolean,narrow:boolean,mode:"overlap"|"model"|"smoke"="overlap",slowCatalog=false,denySample=false){
  vi.spyOn(HTMLElement.prototype,"getClientRects").mockReturnValue([new DOMRect(1,1,28,30)] as unknown as DOMRectList);
  HTMLElement.prototype.scrollIntoView=vi.fn();
  vi.spyOn(window,"innerWidth","get").mockReturnValue(narrow?980:1360);
  const history:Header[]=[], phases:number[]=[], submitted:{skill_id:string;model_port:number|null}[]=[];
  const commands:string[]=[];
  let release!:()=>void;
  function read(id:string){
    const head=history.find(h=>h.id===id)!;
    const review=head.status==="review";
    return {head,skill:skills[review?1:0],options:blankOptions(),can_finalize:review,steps:[],warnings:[],error:"",
      extension:review?"xlsx":"",sha256:review?"a".repeat(64):"",receipt:null,inference:null,
      preview:review?{net_difference_cents:-8000,needs_review:false,groups:[group]}:null};
  }
  vi.mocked(invoke).mockImplementation((async(cmd:string,args:any)=>{
    commands.push(cmd);
    switch(cmd){
      case "trial_ui_check":
        phases.push(args.phase);
        if(args.phase===1100)throw Error("在普通验收进入技能页前结束本测试");
        if(args.phase===7)return mode==="overlap";
        if(args.phase===5)return mode==="model";
        if(args.phase===1450&&!ready)throw Error("未开启隔离端点");
        if(args.phase===1452)release();
        return true;
      case "current_identity":return null;
      case "workspace_info":return {data_root:"临时工作区"};
      case "list_trial_skills":
        if(slowCatalog)await new Promise(resolve=>setTimeout(resolve,650));
        return skills;
      case "match_trial_skills":return {candidates:[],notice:null,local_only:true};
      case "trial_history":return [...history];
      case "trial_job":return read(args.id);
      case "sample_attachments":
        if(denySample)throw Error("测试拒绝提交材料");
        return (args.example==="C"?["进度.csv","a.jpg","b.jpg"]:["流水.csv","台账.csv"])
        .map((name,i)=>({name,id:args.example+i,size:14,sha256:"a".repeat(64),expires_at:Date.now()+600000}));
      case "trial_create":{
        const r=args.request,weekly=r.skill_id==="builtin-weekly";
        submitted.push({skill_id:r.skill_id,model_port:r.model_port});
        history.push({id:r.id,title:r.title,project:"",created_at:Date.now(),updated_at:Date.now(),files:[],
          skill_name:r.skill_id,status:weekly?"preparing":"review",generation:weekly?2:6,revision:weekly?0:1,
          progress:weekly?{phase:"planning",label:"等待本机模型核对处理方案",completed:0,total:3}:undefined});
        if(weekly)await new Promise<void>(resolve=>{release=resolve;});
        return read(r.id);
      }
      case "trial_action":
        if(args.action!=="cancel"||args.id!==history[0]?.id||args.generation!==2)throw Error("不应操作其它任务");
        history[0]={...history[0],status:"cancelled",generation:3,progress:undefined};
        return read(args.id);
      default:throw Error("意外的操作");
    }
  }) as typeof invoke);
  render(<StrictMode><App/></StrictMode>);
  await screen.findByTestId("task-input");
  const result=verifyDesktop();
  await waitFor(()=>result,{timeout:6000});
  return {phases,history,submitted,commands};
}

it.each([true,false])("T07/T20 从今日任务停止周报，晚到回执不抢回对账草稿，窄屏 %s",async narrow=>{
  const {phases,history,submitted,commands}=await exercise(true,narrow);
  expect(phases).toEqual([7,1450,1451,1452,1]);
  expect(submitted).toEqual([{skill_id:"builtin-weekly",model_port:18638},{skill_id:"builtin-recon",model_port:null}]);
  expect(history.map(h=>h.status)).toEqual(["cancelled","review"]);
  expect(screen.getByTestId("task-receipt").textContent).toBe(history[1].id);
  expect(commands.filter(c=>c==="trial_action")).toHaveLength(1);
  expect(commands).not.toContain("trial_prepare");
  expect(commands).not.toContain("trial_confirm");
  expect(commands).not.toContain("trial_model");
},8000);

it("独立端点未准备好时不设置端口，不运行任何样例或回退普通验收",async()=>{
  const {phases,commands}=await exercise(false,false);
  expect(phases).toEqual([7,1450,450]);
  expect(commands).not.toContain("sample_attachments");
  expect(commands).not.toContain("trial_create");
  expect(localStorage.length).toBe(0);
});

it.each(["model","smoke"] as const)("既有 %s 验收仍从技能页开始，不进入双任务分支",async mode=>{
  const {phases}=await exercise(true,false,mode);
  expect(phases).toEqual([7,5,1100,100]);
  expect(localStorage.getItem("rh-trial-loopback-port")).toBe(mode==="model"?"18638":null);
});

it("T07 首次打开工作台但技能尚未加载时，不能提前发起样例",async()=>{
  const {phases,submitted}=await exercise(true,false,"overlap",true);
  expect(phases).toEqual([7,1450,1451,1452,1]);
  expect(submitted.map(r=>r.skill_id)).toEqual(["builtin-weekly","builtin-recon"]);
},8500);

it("T07 安装样例读取失败时报告材料步骤，不会提交任务",async()=>{
  const {phases,submitted}=await exercise(true,false,"overlap",false,true);
  expect(phases).toEqual([7,1450,463]);
  expect(submitted).toHaveLength(0);
},8500);
