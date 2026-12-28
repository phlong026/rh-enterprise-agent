// 使用与打包桌面相同的 IPC 名称验证工作台，不用样本任务支撑正常界面。
import {beforeEach, describe, it, expect,vi} from "vitest";
import {act,fireEvent,render,screen,waitFor} from "@testing-library/react";
import {listen} from "@tauri-apps/api/event";
import {invoke} from "@tauri-apps/api/core";
import App from "./App";

vi.mock("@tauri-apps/api/core",()=>({invoke:vi.fn()}));
vi.mock("@tauri-apps/api/event",()=>({listen:vi.fn(async()=>()=>{})}));
const skill={skill_id:"builtin-recon",name:"财务对账",kind:"recon",version:"1",source:"builtin",state:"active"};
const pick={id:"file-1",name:"十二月流水.csv",size:10,expires_at:Date.now()+500000,sha256:"1".repeat(64)};
const opts={project:"",title:"",next_week:"",period:"",previous_pct:null,planned_pct:null,page_notes:[],page_titles:[]};
const head={id:"task-12345678",title:"核对本月收款",files:[],skill_name:"财务对账",project:"",created_at:Date.now(),updated_at:Date.now(),status:"awaiting",revision:0,generation:1};
const job={head,skill,options:opts,preview:null,warnings:[],steps:[],error:"",sha256:"",extension:"",receipt:null,inference:null};
const send=vi.fn();
let rows:typeof head[]=[];
const calls=(name:string)=>vi.mocked(invoke).mock.calls.filter(c=>c[0]===name);
beforeEach(()=>{
  vi.clearAllMocks(); localStorage.clear(); rows=[];
  send.mockImplementation(async()=>{rows=[head];return job;});
  vi.mocked(invoke).mockImplementation((async (cmd:string)=>{
    switch(cmd) {
      case "current_identity":return null;
      case "list_trial_skills":return [skill];
      case "trial_history":return rows;
      case "match_trial_skills":return {candidates:[],notice:null,local_only:true};
      case "pick_business_files":return [pick];
      case "sample_attachments":return [pick,{...pick,id:"file-2",name:"台账.csv"}];
      case "trial_create":return send();
      case "trial_job":return job;
      default:return [];
    }
  }) as typeof invoke);
});
async function openHome(){
  render(<App/>);
  return await screen.findByTestId("task-input") as HTMLTextAreaElement;
}
function change(input:HTMLElement,value:string){fireEvent.change(input,{target:{value}});}
const submit=()=>fireEvent.click(screen.getByTestId("send-task"));
async function openSamples(){
  const menu=screen.getByRole("button",{name:"试用样例"}) as HTMLButtonElement;
  await waitFor(()=>expect(menu.disabled).toBe(false));
  fireEvent.click(menu);
}
describe("AC05A 工作台导航和真实历史",()=>{
  it("初次没有演示任务，切换搜索和项目保留草稿、滚动与选中项",async()=>{
    const input=await openHome();
    expect(screen.queryByText("审阅采购合同")).toBeNull();
    change(input,"整理周报");
    const main=screen.getByTestId("main-scroll");main.scrollTop=120;
    fireEvent.click(screen.getByTestId("nav-search"));
    expect(screen.getByTestId("nav-search").getAttribute("aria-current")).toBe("page");
    expect(main.scrollTop).toBe(0);
    fireEvent.click(screen.getByTestId("nav-projects"));
    fireEvent.click(screen.getByTestId("nav-home"));
    expect(main.scrollTop).toBe(120);
    expect((screen.getByTestId("task-input") as HTMLTextAreaElement).value).toBe("整理周报");
  });
  it("最近任务来自持久历史，点击打开原任务号",async()=>{
    rows=[head];await openHome();
    fireEvent.click((await screen.findAllByText(head.title))[0]);
    await waitFor(()=>expect(calls("trial_job")[0]?.[1]).toMatchObject({id:head.id,scope:"local"}));
    expect(calls("trial_create")).toHaveLength(0);
  });
});
describe("AC05B 提交安全",()=>{
  it("空白禁止，中文选词及换行不提交，组合结束回车提交一次",async()=>{
    const input=await openHome();
    expect((screen.getByTestId("send-task") as HTMLButtonElement).disabled).toBe(true);
    change(input,head.title);
    fireEvent.compositionStart(input);fireEvent.keyDown(input,{key:"Enter"});
    fireEvent.compositionEnd(input);fireEvent.keyDown(input,{key:"Enter",shiftKey:true});
    expect(send).not.toHaveBeenCalled();
    fireEvent.keyDown(input,{key:"Enter"});
    await waitFor(()=>expect(send).toHaveBeenCalledTimes(1));
    expect(calls("trial_create")[0][1]).toMatchObject({scope:"local",request:{title:head.title,files:[],model_port:null}});
  });
  it("双击只创建一次，提交期间新草稿不随旧回执清空",async()=>{
    let finish!:(value:unknown)=>void;
    send.mockReturnValueOnce(new Promise(resolve=>{finish=resolve;}));
    const input=await openHome();change(input,"第一条");submit();submit();
    expect(send).toHaveBeenCalledTimes(1);
    expect((screen.getByTestId("send-task") as HTMLButtonElement).disabled).toBe(true);
    change(input,"第二条");finish(job);
    await waitFor(()=>expect(calls("trial_history").length).toBeGreaterThan(1));
    expect((screen.getByTestId("task-input") as HTMLTextAreaElement).value).toBe("第二条");
  });
  it("成功进入任务，返回新任务清空原草稿",async()=>{
    change(await openHome(),head.title);submit();
    expect((await screen.findByTestId("task-receipt")).textContent).toContain(head.id);
    fireEvent.click(screen.getByTestId("nav-home"));
    expect((screen.getByTestId("task-input") as HTMLTextAreaElement).value).toBe("");
  });
  it("宿主拒绝时保留输入和重试能力",async()=>{
    send.mockRejectedValueOnce("任务描述不能为空");
    change(await openHome(),"x");submit();
    expect((await screen.findByTestId("task-error")).textContent).toContain("任务描述不能为空");
    expect((screen.getByTestId("send-task") as HTMLButtonElement).disabled).toBe(false);
  });
});
describe("真实选择器和显式示例",()=>{
  it("只用宿主选取、移除文件，未调用历史样本接口",async()=>{
    await openHome();fireEvent.click(screen.getByTestId("pick-files"));
    expect((await screen.findByTestId("file-chip-file-1")).textContent).toContain(pick.name);
    expect(calls("pick_business_files")).toHaveLength(1);
    expect(calls("list_samples")).toHaveLength(0);
    fireEvent.click(screen.getByLabelText("移除 十二月流水.csv"));
    expect(screen.queryByTestId("file-chip-file-1")).toBeNull();
  });
  it("试用材料要先明确选择，再由用户确认提交",async()=>{
    await openHome();
    await openSamples();
    fireEvent.click(screen.getByRole("button",{name:/收款对账/}));
    await screen.findByTestId("file-chip-file-2");
    expect(send).not.toHaveBeenCalled();submit();
    expect(calls("trial_create")[0][1]).toMatchObject({request:{files:["file-1","file-2"],skill_id:"builtin-recon",model_port:null}});
    await screen.findByTestId("task-receipt");
  });
});

describe("项目与试用样例",()=>{
 it("同名且有两个生效版本时禁止自动提交，允许明确选择来源",async()=>{
   const original=vi.mocked(invoke).getMockImplementation()!;
   vi.mocked(invoke).mockImplementation((async(cmd:string,args?:any)=>cmd==="list_trial_skills"?
    [skill,{...skill,skill_id:"personal-r",source:"personal"}]:original(cmd,args)) as typeof invoke);
   const input=await openHome();change(input,"对账");
   await screen.findByText("财务对账");
   submit();
   expect((await screen.findByTestId("task-error")).textContent).toContain("同名");
   expect(calls("trial_create")).toHaveLength(0);
   fireEvent.click(screen.getByText("财务对账"));
   fireEvent.click(screen.getByText("个人 · 1"));
   submit();await waitFor(()=>expect(calls("trial_create")).toHaveLength(1));
   expect(calls("trial_create")[0][1]).toMatchObject({request:{skill_id:"personal-r"}});
 });
 it("切换项目后只显示适用范围内的技能，并把项目传给宿主匹配",async()=>{
   const original=vi.mocked(invoke).getMockImplementation()!;
   vi.mocked(invoke).mockImplementation((async(cmd:string,args?:any)=>cmd==="list_trial_skills"?
    [skill,{...skill,skill_id:"personal-r",name:"园区对账",project:"园区",source:"personal"}]:original(cmd,args)) as typeof invoke);
   const input=await openHome();
   change(input,"对账");
   const opener=await screen.findByText("财务对账");
   fireEvent.click(opener);
   expect(screen.queryByText("园区对账")).toBeNull();
   fireEvent.click(screen.getByLabelText("更多选项"));
   fireEvent.click(screen.getByText("填写项目与参数"));
   change(screen.getByLabelText("项目"),"园区");
   await waitFor(()=>expect(invoke).toHaveBeenCalledWith("match_trial_skills",{query:"对账",project:"园区"}));
   fireEvent.click(opener);
   expect(screen.getByText("园区对账")).toBeTruthy();
 });
 it("迟到的样例不替换用户新写的输入",async()=>{
   let finish!:(items:typeof pick[])=>void;
   const result=new Promise<typeof pick[]>(resolve=>{finish=resolve;});
   const original=vi.mocked(invoke).getMockImplementation()!;
   vi.mocked(invoke).mockImplementation((async(cmd:string,args?:any)=>cmd==="sample_attachments"?result:original(cmd,args)) as typeof invoke);
   const input=await openHome();
   await openSamples();
   fireEvent.click(screen.getByText("收款对账"));
   await waitFor(()=>expect(calls("sample_attachments")).toHaveLength(1));
   change(input,"请保留我的修改");finish([pick]);
   await waitFor(()=>expect((screen.getByText("收款对账").closest("button") as HTMLButtonElement).disabled).toBe(false));
   expect(input.value).toBe("请保留我的修改");
   expect(screen.queryByText(pick.name)).toBeNull();
 });
 it("只有一个获准企业技能时允许选择匹配样例",async()=>{
   const original=vi.mocked(invoke).getMockImplementation()!;
   vi.mocked(invoke).mockImplementation((async(cmd:string,args?:any)=>cmd==="list_trial_skills"?
     [{...skill,source:"enterprise",skill_id:"s-recon"}]:original(cmd,args)) as typeof invoke);
   await openHome();
   await openSamples();
   fireEvent.click(screen.getByText("收款对账"));
   await screen.findByText(pick.name);
   submit();await waitFor(()=>expect(calls("trial_create")).toHaveLength(1));
   expect(calls("trial_create")[0][1]).toMatchObject({request:{skill_id:"s-recon"}});
 });
});

it("休眠返回后回查企业会话，失效时卸载旧工作区并提示重新配对", async () => {
 const user={tenant_id:"firm",device_id:"test",subject:"alice",role:"工程",port:17880,scope:"scoped",expires_at:Date.now()+300000,offline:true};
 vi.mocked(invoke).mockResolvedValueOnce(user);
 const draft=await openHome();
 change(draft,"不能复制给本机的企业文稿");
 fireEvent.focus(window);
 const warning=await screen.findByText(/企业会话已到期/);
 expect(warning.textContent).toContain("重新配对");
 expect(calls("current_identity").length).toBeGreaterThan(1);
 expect((screen.getByTestId("task-input") as HTMLTextAreaElement).value).toBe("");
 expect(calls("logout_workspace")).toHaveLength(0);
});
it("到期的企业身份无需切换页面就会被重新核对", async () => {
 vi.mocked(invoke).mockResolvedValueOnce({tenant_id:"firm",device_id:"test",subject:"alice",role:"工程",port:17880,scope:"short",expires_at:Date.now()+50});
 await openHome();
 expect(await screen.findByText(/企业会话已到期/)).toBeTruthy();
 expect(calls("current_identity")).toHaveLength(2);
});

it("从项目与搜索新建时不会恢复离开项目时失效的技能",async()=>{
 const fallback=vi.mocked(invoke).getMockImplementation()!;
 vi.mocked(invoke).mockImplementation((async(cmd:string,args?:any)=>{
   if(cmd==="list_trial_skills")return [skill,{...skill,skill_id:"personal-r",name:"园区对账",project:"园区",source:"personal"}];
   if(cmd==="match_trial_skills")return {local_only:true,notice:null,candidates:[
     {...skill,score:100,name_conflict:false},
     {...skill,skill_id:"personal-r",name:"园区对账",source:"personal",score:12,name_conflict:false}
   ]};
   if(cmd==="list_trial_projects")return ["园区","小区"].map(name=>({name,tasks:0,updated_at:1}));
   if(cmd==="search_trial_jobs")return {hits:[],notice:null,next_offset:null};
   if(cmd==="list_project_library")return {project:args.project,sources:[],hits:[],memories:[],invalidated:0};
   return fallback(cmd,args);
 }) as typeof invoke);
 const input=await openHome();
 change(input,"对账");
 fireEvent.click(screen.getByLabelText("更多选项"));
 fireEvent.click(screen.getByText("填写项目与参数"));
 change(screen.getByLabelText("项目"),"园区");
 fireEvent.click(await screen.findByText("财务对账"));
 fireEvent.click(screen.getByText("园区对账"));
 fireEvent.click(screen.getByTestId("nav-projects"));
 fireEvent.click(await screen.findByText("小区"));
 fireEvent.click(screen.getByRole("button",{name:"新建任务"}));
 await screen.findByTestId("task-input");
 fireEvent.click(screen.getByTestId("nav-search"));
 await screen.findByRole("option",{name:"园区"});
 change(screen.getByTestId("project-filter"),"园区");
 fireEvent.click(screen.getByRole("button",{name:"新建任务"}));
 await screen.findByTestId("task-input");
 expect(screen.queryByText("园区对账")).toBeNull();
 expect(screen.getByText("财务对账")).toBeTruthy();
 submit();
 await waitFor(()=>expect(calls("trial_create")).toHaveLength(1));
 expect(calls("trial_create")[0][1]).toMatchObject({request:{skill_id:"builtin-recon",options:{project:"园区"}}});
});

it("窗口重新聚焦时在任务号和版本均未改变的情况下撤下已失效的预览",async()=>{
 const original=vi.mocked(invoke).getMockImplementation()!;
 const ready={...job,can_finalize:true,sha256:"draft",extension:"xlsx",head:{...head,status:"review",revision:1},
   preview:{groups:[{store:"试用",date:"2026-12-01",doc_no:"001",flow_rows:[2],ledger_rows:[2],flow_cents:100,
     ledger_cents:100,diff_cents:0,status:"matched"}],needs_review:false,net_difference_cents:0}};
 let revoked=false;
 rows=[ready.head];
 vi.mocked(invoke).mockImplementation((async(cmd:string,args?:any)=>{
    if(cmd==="trial_job")return revoked?{...ready,unavailable:true,can_finalize:false,error:"文件已更改，请重新选择"}:ready;
    return original(cmd,args);
 }) as typeof invoke);
 await openHome();
 fireEvent.click((await screen.findAllByText(head.title))[0]);
 await screen.findByRole("button",{name:"另存为"});
 revoked=true;
 fireEvent.focus(window);
 expect(await screen.findByText("文件已更改，请重新选择")).toBeTruthy();
 expect(screen.queryByRole("button",{name:"另存为"})).toBeNull();
 expect(calls("trial_create")).toHaveLength(0);
});

it("隔离身份在完整工作台中不能导入个人技能或同步企业", async()=>{
 vi.mocked(invoke).mockResolvedValueOnce({tenant_id:"qa",device_id:"desk",subject:"isotest",role:"工程",port:0,scope:"isolated",expires_at:Date.now()+90000,offline:true,isolated:{"s-weekly":"sha256:"+"c".repeat(64)}});
 await openHome();
 fireEvent.click(screen.getByTestId("nav-skills"));
 expect(await screen.findByText(/隔离介质 · 仅显示/)).toBeTruthy();
 expect(screen.queryByText("从本地导入")).toBeNull();
 expect(screen.queryByText("同步企业技能")).toBeNull();
});

it("个人区重新聚焦时检测已完成的离线登记导入并清除旧草稿",async()=>{
 const input=await openHome();
 change(input,"别带入下一账号");
 const before=vi.mocked(invoke).getMockImplementation()!;
 vi.mocked(invoke).mockImplementation((async(cmd:string,args?:any)=>cmd==="current_identity"?
   {tenant_id:"qa",device_id:"desk",subject:"isotest",role:"工程",port:0,scope:"isolated",expires_at:Date.now()+90000,offline:true,isolated:{"s-weekly":"sha256:"+"d".repeat(64)}}:before(cmd,args)) as typeof invoke);
 fireEvent.focus(window);
 expect(await screen.findByText("离线 · isotest")).toBeTruthy();
 expect((screen.getByTestId("task-input") as HTMLTextAreaElement).value).toBe("");
});

function historyChanged(){
  const subscribed=vi.mocked(listen).mock.calls.filter(c=>c[0]==="trial-history-changed").pop();
  expect(subscribed,"未订阅宿主已提交的进度").toBeDefined();
  subscribed![1]({event:"trial-history-changed",id:1,payload:null});
}
function submitted(i:number){
  return (calls("trial_create")[i][1] as {request:{id:string;title:string}}).request;
}
function preparing(id:string,title:string,generation=1){
  return {...head,id,title,generation,status:"preparing",progress:{phase:"executing",label:"核对本轮材料",completed:generation-1,total:7}};
}

it("AC07A 第一单有落库进度后可继续提交，迟到的完成不能解锁第二单或抢回页面",async()=>{
  const original=vi.mocked(invoke).getMockImplementation()!;
  vi.mocked(invoke).mockImplementation((async(cmd:string,a?:any)=>{
    if(cmd==="trial_job")return {...job,head:rows.find(row=>row.id===a.id)};
    return original(cmd,a);
  }) as typeof invoke);
  let finishFirst!:(value:unknown)=>void,finishSecond!:(value:unknown)=>void;
  send.mockReturnValueOnce(new Promise(resolve=>{finishFirst=resolve;}))
    .mockReturnValueOnce(new Promise(resolve=>{finishSecond=resolve;}));
  const input=await openHome();
  change(input,"第一项对账");submit();
  await waitFor(()=>expect(send).toHaveBeenCalledTimes(1));
  const a=submitted(0);
  const before=calls("trial_history").length;
  rows=[preparing(a.id,a.title)];
  for(let n=0;n<12;n++)historyChanged();
  expect((await screen.findByTestId("task-receipt")).textContent).toBe(a.id);
  expect(calls("trial_history")).toHaveLength(before+1);
  fireEvent.click(screen.getByTestId("nav-home"));
  const next=await screen.findByTestId("task-input") as HTMLTextAreaElement;
  expect(next.value).toBe("");
  change(next,"第二项汇总");submit();
  await waitFor(()=>expect(send).toHaveBeenCalledTimes(2));
  const b=submitted(1);
  expect(b.id).not.toBe(a.id);
  const doneA={...head,id:a.id,title:a.title,status:"review",generation:9,revision:1};
  rows=[doneA];
  await act(async()=>{finishFirst({...job,head:doneA});});
  expect(next.value).toBe(b.title);
  expect((screen.getByTestId("send-task") as HTMLButtonElement).disabled).toBe(true);
  submit();expect(send).toHaveBeenCalledTimes(2);
  rows=[preparing(b.id,b.title,2),doneA];historyChanged();
  expect((await screen.findByTestId("task-receipt")).textContent).toBe(b.id);
  fireEvent.click(screen.getByRole("button",{name:"今日任务"}));
  expect(screen.getByTestId("board-confirm").textContent).toContain(a.title);
  expect(screen.getByTestId("board-working").textContent).toContain(b.title);
  expect(screen.getByTestId("board-done").textContent).not.toContain(a.title);
  const doneB={...doneA,id:b.id,title:b.title};
  rows=[doneB,doneA];
  await act(async()=>{finishSecond({...job,head:doneB});});
  await waitFor(()=>expect(screen.getByTestId("board-confirm").textContent).toContain(b.title));
  expect(screen.getByTestId("task-receipt").textContent).toBe(b.id);
  expect(calls("trial_create")).toHaveLength(2);
});

it("AC07B 切换项目列表后已接收的旧任务不跳转，旧通知不能让任务进度倒退",async()=>{
  let finish!:(v:unknown)=>void;
  send.mockReturnValueOnce(new Promise(resolve=>{finish=resolve;}));
  const input=await openHome();
  change(input,"正在执行的任务");submit();
  await waitFor(()=>expect(send).toHaveBeenCalledTimes(1));
  const a=submitted(0);
  fireEvent.click(screen.getByTestId("nav-projects"));
  rows=[preparing(a.id,a.title,5)];historyChanged();
  fireEvent.click(screen.getByRole("button",{name:"今日任务"}));
  await waitFor(()=>expect(screen.getByTestId("board-working").textContent).toContain("4 / 7 步"));
  const prev=calls("trial_history").length;
  rows=[preparing(a.id,a.title,2)];historyChanged();
  await waitFor(()=>expect(calls("trial_history").length).toBeGreaterThan(prev));
  expect(screen.getByTestId("board-working").textContent).toContain("4 / 7 步");
  const done={...head,id:a.id,title:a.title,generation:10,revision:1,status:"review"};
  rows=[done];
  await act(async()=>{finish({...job,head:done});});
  expect(screen.getByTestId("nav-projects").getAttribute("aria-current")).toBe("page");
  expect(calls("trial_job")).toHaveLength(0);
});

it("AC07B 已收取的任务返回异常时，仅在仍查看这笔任务时提示，不污染另一张草稿",async()=>{
  const original=vi.mocked(invoke).getMockImplementation()!;
  vi.mocked(invoke).mockImplementation((async(cmd:string,a?:any)=>{
    if(cmd==="trial_job")return {...job,head:rows.find(row=>row.id===a.id)};
    return original(cmd,a);
  }) as typeof invoke);
  let reject!:(e:unknown)=>void;
  send.mockReturnValueOnce(new Promise((_,fail)=>{reject=fail;}));
  change(await openHome(),"保存后另开");submit();
  await waitFor(()=>expect(send).toHaveBeenCalledTimes(1));
  const a=submitted(0);
  rows=[preparing(a.id,a.title)];historyChanged();
  await screen.findByTestId("task-receipt");
  fireEvent.click(screen.getByTestId("nav-home"));
  const draft=screen.getByTestId("task-input") as HTMLTextAreaElement;
  change(draft,"我在编辑另一条");
  await act(async()=>reject("旧任务不可用"));
  expect(screen.queryByRole("alert")).toBeNull();
  expect(draft.value).toBe("我在编辑另一条");
});

describe("T12/T16 本机盘点结果与工作台选择一致",()=>{
  const original={...skill,skill_id:"personal-accounts",source:"personal",name:"个人收款核验",
    version:"1.2.0",files:[],activation_id:"loaded-first",digest:"pkg-a",pinned:false,description:"核对流水",license:"合成测试"};
  const company={...original,skill_id:"s-recon",source:"enterprise",name:"企业对账"};
  const click=(id:string)=>fireEvent.click(screen.getByTestId(id));
  let row=original;
  let checked="copy_invalid";
  beforeEach(()=>{
    row={...original};checked="copy_invalid";
    const base=vi.mocked(invoke).getMockImplementation()!;
    vi.mocked(invoke).mockImplementation(async(cmd,args)=>{
      if(cmd==="list_trial_skills")return [row,company];
      if(cmd==="inspect_trial_skill")return {item:{...row,state:"installed",activation_id:""},duplicate:true,
        existing:checked==="legacy"?{state:"active",verification:"verified"}:
          {state:"active",verification:checked,activation_id:row.activation_id},current_version:null};
      return base(cmd,args);
    });
  });
  async function personal(){
    click("nav-skills");
    click("tab-personal");
    return await screen.findByTestId("state-personal-accounts");
  }
  async function inspect(){
    fireEvent.change(screen.getByTestId("skill-inventory-files"),{target:{files:[new File(["合成"],"原包.zip")]}});
    return (await screen.findByTestId("skill-inventory-results")).textContent;
  }
  it("离开再返回和窗口重新聚焦都不会把已知副本异常的版本恢复为可选",async()=>{
    await openHome();await personal();
    expect(await inspect()).toContain("副本异常");
    expect(screen.queryByTestId("use-personal-accounts")).toBeNull();
    click("nav-home");
    await act(async()=>{fireEvent.focus(window);});
    expect((await personal()).textContent).toContain("副本异常");
    expect(screen.queryByTestId("use-personal-accounts")).toBeNull();
    expect(calls("inspect_trial_skill")).toHaveLength(1);
    expect(calls("install_trial_skill")).toHaveLength(0);
    expect(calls("activate_trial_skill")).toHaveLength(0);
  });
  it("首页菜单与已填写草稿都拒绝失效个人版本，企业同摘要技能仍可选",async()=>{
    const input=await openHome();change(input,"整理个人收款核验");
    await personal();
    click("use-personal-accounts");
    expect((await screen.findByTestId("task-skill")).textContent).toContain(row.name);
    await personal();await inspect();click("nav-home");
    expect(screen.getByTestId("task-skill").textContent).not.toContain(row.name);
    click("task-skill");
    expect(screen.queryByRole("button",{name:/个人收款核验.*个人/})).toBeNull();
    expect(screen.getByRole("button",{name:/企业对账.*企业/})).toBeTruthy();
    click("task-skill");submit();
    expect(await screen.findByText(/请重新选择/)).toBeTruthy();
    expect(calls("trial_create")).toHaveLength(0);
    expect((screen.getByTestId("task-input") as HTMLTextAreaElement).value).toBe("整理个人收款核验");
  });
  it("单包复核发现回执异常后，文字点名不能悄悄转成同类型的企业技能或普通任务",async()=>{
    checked="receipt_invalid";
    await openHome();await personal();
    fireEvent.change(screen.getByTestId("skill-file"),{target:{files:[new File(["合成"],"原包.zip")]}});
    expect((await screen.findByTestId("skill-review")).textContent).toContain("回执异常");
    click("nav-home");change(screen.getByTestId("task-input"),"请用个人收款核验做对账");submit();
    expect(calls("trial_create")).toHaveLength(0);
    expect(await screen.findByText(/请重新选择/)).toBeTruthy();
  });
  it("缺少生效编号的旧预检结果不能解除已有异常",async()=>{
    await openHome();await personal();await inspect();click("nav-home");
    await personal();checked="legacy";
    expect(await inspect()).toContain("待核对");
    expect(screen.queryByTestId("use-personal-accounts")).toBeNull();
    click("nav-home");click("task-skill");
    expect(screen.queryByRole("button",{name:/个人收款核验.*个人/})).toBeNull();
  });
  it.each(["复检通过","更换生效回执","更换版本和摘要"])("只有%s后对应技能可再次选用",async mode=>{
    await openHome();await personal();await inspect();click("nav-home");
    if(mode==="复检通过"){
      expect((await personal()).textContent).toContain("副本异常");
      checked="verified";
      expect(await inspect()).toContain("已生效");
    }else{
      row=mode==="更换生效回执"?{...row,activation_id:"loaded-again"}:{...row,version:"2.0.0",digest:"pkg-b"};
      await act(async()=>{fireEvent.focus(window);});
      await personal();
    }
    click("use-personal-accounts");
    const shown=await screen.findByTestId("task-skill");
    expect(shown.textContent).toContain(row.name);
    expect(shown.textContent).toContain(row.version);
  });
});

it("AC14B 列表仍显示旧技能时，重新聚焦后选用不会带入相同编号的新回执",async()=>{
 const base=vi.mocked(invoke).getMockImplementation()!;
 let current={...skill,files:[],activation_id:"first",digest:"first-body",pinned:false};
 vi.mocked(invoke).mockImplementation((async(cmd:string,args?:any)=>
   cmd==="list_trial_skills"?[current]:base(cmd,args)) as typeof invoke);
 await openHome();
 fireEvent.click(screen.getByTestId("nav-skills"));
 const select=await screen.findByTestId("use-builtin-recon");
 const before=calls("list_trial_skills").length;
 current={...current,activation_id:"re-enabled"};
 await act(async()=>{fireEvent.focus(window);});
 expect(calls("list_trial_skills").length).toBeGreaterThan(before);
 fireEvent.click(select);
 expect(screen.getByRole("alert").textContent).toContain("重新选择");
 expect(screen.queryByTestId("task-input")).toBeNull();
 expect(calls("trial_create")).toHaveLength(0);
 await waitFor(()=>expect(calls("list_trial_skills").length).toBeGreaterThan(before+1));
 fireEvent.click(await screen.findByTestId("use-builtin-recon"));
 expect(await screen.findByTestId("task-input")).toBeTruthy();
});
