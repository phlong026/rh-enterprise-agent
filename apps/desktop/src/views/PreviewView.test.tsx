import {it,expect,vi} from "vitest";
import {useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {act,fireEvent,render,screen,waitFor,within} from "@testing-library/react";
import {blankOptions,trial,type Job} from "../lib/trial";
import PreviewView from "./PreviewView";
vi.mock("@tauri-apps/api/core",()=>({invoke:vi.fn()}));
const j:Job={head:{id:"existing",title:"整理工程例会",project:"云栖庭院",files:[],skill_name:"会议纪要",created_at:1,updated_at:1,status:"review",revision:2,generation:4},
  extension:"docx",skill:{name:"会议纪要",kind:"minutes",skill_id:"builtin-minutes",title:"",note:"",digest:"sha256:abc",activation_id:"a",version:"1.0.0"},options:blankOptions(),
  preview:{title:"工程例会",decisions:["下周进场"],actions:[{index:1,text:"安排丈量",owner:"待补",due:"待补",source_quote:"安排丈量"}]},sha256:"digest",can_finalize:true,steps:[],receipt:null,inference:null,approved_fields:{action_count:1},warnings:[],error:""};
const grant={id:"once",revision:2,generation:4,sha256:"digest",task_id:"existing",target:"试用.docx",bytes:1202,expires_at:Date.now()+50000};
it("请求记录标明本次模型路由，供查单核对",()=>{
 setup({...j,inference:{request_id:"review-one",route:"enterprise",model:"local-llama",revision:2,status:"settled",fields:{action_count:1},tokens:12,output:"核对一项",error:"",cost_cents:100}});
 expect(screen.getByText("local-llama")).toBeTruthy();
});
function setup(job=j,port:number|null=null){
 const api={...trial("local"),photos:vi.fn(async(_job:Job):Promise<string[]>=>[]),revise:vi.fn(async():Promise<Job>=>job),action:vi.fn(async(_head:Job["head"],_action:string):Promise<Job>=>job),prepare:vi.fn(async()=>grant),confirm:vi.fn(async()=>({...j,head:{...j.head,status:"done" as const},receipt:{receipt_id:"local-proof",target:"试用.docx",sha256:j.sha256,request_id:"once",at:2,revision:2,inputs:[],skill_digest:"abc"}})),job:vi.fn(async():Promise<Job>=>({...j,head:{...j.head,revision:1},can_finalize:false,sha256:"old"})),review:vi.fn(async()=>j)};
 const update=vi.fn();
 function node(value:Job){return <PreviewView api={api} job={value} skills={[]} update={update} port={port} managed={false} refresh={vi.fn()} onSettings={vi.fn()}/>;}
 const page=render(node(job));
 return {api,update,replace:(value:Job)=>page.rerender(node(value))};
}
it("AC09A 任务与实际来源保留，另存必须二次确认",async()=>{
 const {api,update}=setup();expect(screen.getByTestId("task-receipt").textContent).toContain(j.head.id);
 fireEvent.click(screen.getByRole("button",{name:"另存为"}));
 const dialog=await screen.findByRole("dialog");expect(dialog.textContent).toContain("试用.docx");
 expect(api.confirm).not.toHaveBeenCalled();
 fireEvent.click(screen.getByRole("button",{name:"确认另存"}));
 await waitFor(()=>expect(api.confirm).toHaveBeenCalledWith("once"));
 expect(update).toHaveBeenCalledWith(expect.objectContaining({receipt:expect.objectContaining({receipt_id:"local-proof"})}));
});
it("AC09B 旧版本仅供查看，不能另存",async()=>{
 const {api}=setup();fireEvent.change(screen.getByLabelText("草稿版本"),{target:{value:"1"}});
 expect(await screen.findByText(/历史版本只读/)).toBeTruthy();
 expect(screen.queryByRole("button",{name:"另存为"})).toBeNull();
 expect(api.job).toHaveBeenCalledWith("existing",1);
 const diff=screen.getByTestId("revision-diff") as HTMLDetailsElement;
 expect(diff.open).toBe(false);
 expect(diff.textContent).toContain("V1 → V2");
 fireEvent.click(screen.getByRole("button",{name:"返回当前任务"}));
 expect(screen.queryByTestId("revision-diff")).toBeNull();
});
it("AC09B 迟到的旧确认随新版本清空",async()=>{
 const {replace}=setup();fireEvent.click(screen.getByRole("button",{name:"另存为"}));
 await screen.findByRole("dialog");
 replace({...j,head:{...j.head,revision:3,generation:5},sha256:"changed"});
 expect(screen.queryByRole("dialog")).toBeNull();
});
function weeklyDraft(revision:number):Job{
 const skill_id=revision===1?"personal-old":"builtin-weekly";
 const pages=["cover","overall","breakdown","photos","deviation","next_week"].map((kind,i)=>({
   kind,index:i+1,title:"周报 V"+revision+" 第 "+(i+1)+" 页",fields:i?{}:{项目:j.head.project},photos:i===3?["现场照片 1"]:[],
 }));
 return {...j,head:{...j.head,revision},extension:"pptx",sha256:"pptx-v"+revision,preview:{pages},
   skill:{...j.skill!,kind:"weekly",name:revision===1?"已移走的个人周报":"内置周报",skill_id,digest:skill_id}};
}
const historicalPhoto="data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==";
async function oldPhotoPage(late?:Promise<string[]>){
 const view=setup(weeklyDraft(2));
 view.api.job.mockResolvedValueOnce(weeklyDraft(1));
 view.api.photos.mockReturnValueOnce(late??Promise.resolve([historicalPhoto]));
 fireEvent.change(screen.getByLabelText("草稿版本"),{target:{value:"1"}});
 await screen.findByText("已移走的个人周报");
 for(let i=0;i<3;i++)fireEvent.click(screen.getByRole("button",{name:"下一页"}));
 return view;
}
it("AC09B 聚焦时即使当前稿未换代，也关闭原技能的旧照片、版本差异和历史预览",async()=>{
 const {api,replace}=await oldPhotoPage();
 expect((await screen.findByRole("img")).getAttribute("src")).toBe(historicalPhoto);
 fireEvent.click(screen.getByText("版本差异"));
 await screen.findByText("成果摘要");
 fireEvent.focus(window);
 replace(weeklyDraft(2));
 expect(screen.queryByTestId("revision-diff")).toBeNull();
 expect(screen.queryByText("已移走的个人周报")).toBeNull();
 expect(screen.queryByRole("img")).toBeNull();
 expect((screen.getByLabelText("草稿版本") as HTMLSelectElement).value).toBe("2");
 expect(screen.getByText(/请重新选择草稿版本/)).toBeTruthy();
 expect(api.job).toHaveBeenCalledTimes(1);
 api.job.mockRejectedValueOnce("原技能已移走");
 fireEvent.change(screen.getByLabelText("草稿版本"),{target:{value:"1"}});
 expect((await screen.findByRole("alert")).textContent).toContain("原技能已移走");
 expect(screen.queryByTestId("revision-diff")).toBeNull();
});
it("AC09B 在途的历史请求聚焦后失效，旧响应不能覆盖重新选择的历史版本",async()=>{
 const {api}=setup({...j,head:{...j.head,revision:3}});
 const pending=deferred<Job>();
 api.job.mockReturnValueOnce(pending.promise).mockResolvedValueOnce({...j,can_finalize:false});
 const selector=screen.getByLabelText("草稿版本") as HTMLSelectElement;
 fireEvent.change(selector,{target:{value:"1"}});
 expect(selector.disabled).toBe(true);
 fireEvent.focus(window);
 expect(selector.disabled).toBe(false);
 fireEvent.change(selector,{target:{value:"2"}});
 await screen.findByText(/历史版本只读/);
 await act(async()=>pending.resolve({...j,head:{...j.head,revision:1},sha256:"old"}));
 expect(selector.value).toBe("2");
 expect(screen.getByTestId("revision-diff").textContent).toContain("V2 → V3");
});
it("聚焦前的历史照片在关闭预览后到达，不会出现在当前稿",async()=>{
 const pending=deferred<string[]>();
 const {api}=await oldPhotoPage(pending.promise);
 fireEvent.focus(window);
 await act(async()=>pending.resolve([historicalPhoto]));
 expect(screen.queryByRole("img")).toBeNull();
 expect(screen.queryByTestId("revision-diff")).toBeNull();
 expect(api.photos.mock.calls.map(([job])=>job.head.revision)).toEqual([2,1,2]);
});
it("AC09B 被拒绝时明确保留旧稿，不显示成功回执",async()=>{
 const {api}=setup();api.confirm.mockRejectedValueOnce("原件已变化");
 fireEvent.click(screen.getByRole("button",{name:"另存为"}));
 fireEvent.click(await screen.findByRole("button",{name:"确认另存"}));
 expect(await screen.findByText(/原件已变化/)).toBeTruthy();
 expect(screen.queryByText("local-proof")).toBeNull();
});
it("查验无效或输入缺件不显示定稿按钮，模型不自动发起",async()=>{
 const {api}=setup({...j,can_finalize:false,warnings:["缺少附件"]});
 expect(screen.queryByRole("button",{name:"另存为"})).toBeNull();
 expect(screen.getByText("缺少附件")).toBeTruthy();
 expect(api.review).not.toHaveBeenCalled();
});
it("材料失效时收起已打开的旧预览和确认，保留重新选择入口",async()=>{
 const {replace}=setup();
 fireEvent.click(screen.getByRole("button",{name:"另存为"}));
 await screen.findByRole("dialog");
 const blocked={...j,unavailable:true,can_finalize:false,preview:null,error:"重新选择原件"};
 replace(blocked);
 expect(screen.queryByRole("dialog")).toBeNull();
 expect(screen.queryByTestId("office-preview")).toBeNull();
 expect(screen.queryByText("生成复核建议")).toBeNull();
 expect(screen.queryByRole("button",{name:"另存为"})).toBeNull();
 expect(screen.getByRole("button",{name:/选择本机文件|重新选取材料/})).toBeTruthy();
});
it("原件缺失时仍能核对未决请求，但不能重发或定稿",()=>{
 const pending={...j,unavailable:true,can_finalize:false,approved_fields:null,preview:null,error:"请重新选择",
  inference:{request_id:"old",route:"local" as const,model:"local",status:"pending" as const,fields:{},output:"",error:"",revision:2,tokens:null,cost_cents:null}};
 setup(pending);
 expect(screen.getByRole("button",{name:"停止等待本机模型"})).toBeTruthy();
 expect(screen.queryByText("生成复核建议")).toBeNull();
 expect(screen.queryByRole("button",{name:"另存为"})).toBeNull();
});
it("完成页保留实际回执和 SHA-256",()=>{
 setup({...j,head:{...j.head,status:"done"},can_finalize:false,receipt:{receipt_id:"local-proof",target:"最终稿.docx",sha256:"actual-sha",at:2,request_id:"once",inputs:[],revision:2,skill_digest:"abc"}});
 expect(screen.getByText("local-proof")).toBeTruthy();
 expect(screen.getByText("actual-sha")).toBeTruthy();
});

const batch={digest:"batch-2",started:1,actions:["核对材料","复核行动项"],completed:[
 {label:"已核对原件",receipt:"receipt-read"},{label:"已复核行动项",receipt:"receipt-review"},
],checklist:["核实责任人","对照交付日期"],confirmed:false,rejected:""};
const staged:Job={...j,batch};
const acknowledged:Job={...staged,batch:{...batch,confirmed:true},head:{...j.head,generation:5}};
const processing:Job={...j,head:{...j.head,status:"preparing"},sha256:"",preview:null,can_finalize:false,
 batch:{...batch,completed:batch.completed.slice(0,1)}};
const firstItem=()=>screen.getByRole("checkbox",{name:"核实责任人"}) as HTMLInputElement;
const checkAll=()=>{fireEvent.click(firstItem());fireEvent.click(screen.getByRole("checkbox",{name:"对照交付日期"}));};
const approval=()=>screen.getByRole("button",{name:"确认以上检查项"}) as HTMLButtonElement;
const assertSaveBlocked=()=>{
 for(const name of ["另存为","保存到本机成果目录"]){
  const button=screen.queryByRole("button",{name});
  if(button){expect(button.hasAttribute("disabled")).toBe(true);fireEvent.click(button);}
 }
 expect(screen.queryByRole("dialog")).toBeNull();
};
function deferred<T>(){
 let resolve!:(result:T)=>void;
 const promise=new Promise<T>(done=>{resolve=done;});
 return {promise,resolve};
}
it("清单逐项人工核对，收到本版确认回执后才开放两个另存入口",async()=>{
 const {api,update,replace}=setup(staged,8080);
 api.action.mockResolvedValueOnce(acknowledged);
 expect(firstItem().checked).toBe(false);
 expect(approval().disabled).toBe(true);
 expect(screen.getByRole("button",{name:"生成复核建议"})).toBeTruthy();
 assertSaveBlocked();
 fireEvent.click(firstItem());expect(approval().disabled).toBe(true);
 fireEvent.click(screen.getByRole("checkbox",{name:"对照交付日期"}));
 expect(approval().disabled).toBe(false);assertSaveBlocked();
 expect(api.prepare).not.toHaveBeenCalled();
 fireEvent.click(approval());
 await waitFor(()=>expect(update).toHaveBeenCalledWith(acknowledged));
 expect(api.action).toHaveBeenCalledExactlyOnceWith(staged.head,"acknowledge");
 replace(acknowledged);
 expect(firstItem().checked).toBe(true);expect(firstItem().disabled).toBe(true);
 expect(screen.queryByRole("button",{name:"确认以上检查项"})).toBeNull();
 api.prepare.mockResolvedValue({...grant,generation:5});
 for(const [name,internal] of [["另存为",false],["保存到本机成果目录",true]] as const){
   fireEvent.click(screen.getByRole("button",{name}));
   await screen.findByRole("dialog");
   expect(api.prepare).toHaveBeenLastCalledWith(acknowledged,internal);
   fireEvent.click(screen.getByRole("button",{name:"返回草稿"}));
 }
});
it("未确认清单也能在核对发送内容后生成模型建议，不能发起另存",async()=>{
 const {api}=setup(staged,8080);
 api.review.mockResolvedValueOnce({...staged,head:{...j.head,generation:5}});
 fireEvent.click(screen.getByRole("button",{name:"生成复核建议"}));
 expect(api.review).not.toHaveBeenCalled();
 fireEvent.click(screen.getByRole("button",{name:"确认发送以上数字"}));
 await waitFor(()=>expect(api.review).toHaveBeenCalledWith(staged,8080));
 assertSaveBlocked();
});
it("切换草稿、修改再放弃、返回当前任务均不沿用未提交的勾选",async()=>{
 const {api,replace}=setup(staged);
 fireEvent.click(firstItem());
 replace({...staged,sha256:"new-draft",head:{...j.head,revision:3,generation:6}});
 expect(firstItem().checked).toBe(false);
 fireEvent.click(firstItem());
 fireEvent.click(screen.getByRole("button",{name:"修改草稿"}));
 expect(firstItem().disabled).toBe(true);assertSaveBlocked();
 fireEvent.click(screen.getByRole("button",{name:"放弃修改"}));
 expect(firstItem().checked).toBe(false);
 fireEvent.click(firstItem());
 api.job.mockResolvedValueOnce({...acknowledged,head:{...j.head,revision:1},sha256:"old",batch:{...batch,confirmed:true,digest:"old-batch"}});
 fireEvent.change(screen.getByLabelText("草稿版本"),{target:{value:"1"}});
 await screen.findByText(/历史版本只读/);
 expect(firstItem().disabled).toBe(true);expect(firstItem().checked).toBe(true);
 expect(screen.getByText("old-batch")).toBeTruthy();expect(screen.queryByText(batch.digest)).toBeNull();
 assertSaveBlocked();expect(screen.queryByRole("button",{name:"确认以上检查项"})).toBeNull();
 fireEvent.click(screen.getByRole("button",{name:"返回当前任务"}));
 expect(firstItem().checked).toBe(false);
});
it("未完成、已阻止和已取消批次保留回执，检查项只读",()=>{
 const {replace}=setup(processing);
 expect(screen.getByText(/已完成 1\s*\/\s*2 步/)).toBeTruthy();
 expect(screen.getByText("receipt-read")).toBeTruthy();expect(screen.queryByText("receipt-review")).toBeNull();
 expect(firstItem().disabled).toBe(true);
 replace({...staged,can_finalize:false,batch:{...batch,rejected:"来源列缺失"}});
 expect(screen.getByText(/来源列缺失/)).toBeTruthy();expect(firstItem().disabled).toBe(true);assertSaveBlocked();
 replace({...processing,head:{...processing.head,status:"cancelled",generation:8}});
 expect(screen.getByText("receipt-read")).toBeTruthy();expect(firstItem().disabled).toBe(true);
 expect(screen.queryByRole("button",{name:"停止任务"})).toBeNull();assertSaveBlocked();
});
it("AC07 主面板显示真实动作和回执步数，可在进度旁停止，不隐藏原批次记录",async()=>{
 const running:Job={...processing,head:{...processing.head,
   progress:{phase:"executing",label:"正在复核会议行动项",completed:1,total:2}}};
 const {api,replace,update}=setup(running);
 const panel=screen.getByTestId("task-progress");
 expect(panel.textContent).toContain("正在复核会议行动项");
 expect(panel.textContent).toContain("1 / 2 步");
 expect(screen.getByText("receipt-read")).toBeTruthy();
 const progress=within(panel).getByRole("progressbar") as HTMLProgressElement;
 expect(progress.value).toBe(1);expect(progress.max).toBe(2);
 fireEvent.click(within(panel).getByRole("button",{name:"停止任务"}));
 expect(api.action).not.toHaveBeenCalled();
 const cancelled:Job={...running,head:{...running.head,generation:8,status:"cancelled"}};
 api.action.mockResolvedValueOnce(cancelled);
 fireEvent.click(within(panel).getByRole("button",{name:"确认停止并保留历史"}));
 await waitFor(()=>expect(update).toHaveBeenCalledWith(cancelled));
 expect(api.action).toHaveBeenCalledWith(running.head,"cancel");
 replace(cancelled);
 expect(screen.queryByTestId("task-progress")).toBeNull();
 expect(screen.getByText("receipt-read")).toBeTruthy();
 assertSaveBlocked();
});
it("AC07 模型待回执按处理中展示，不伪造进度或提供草稿定稿和重复执行",()=>{
 const running:Job={...j,head:{...j.head,progress:{phase:"inference",label:"等待模型返回复核意见",completed:0,total:0}},
   inference:{request_id:"recheck",status:"pending",route:"local",model:"本机",fields:{},output:"",error:"",tokens:null,cost_cents:null,revision:2}};
 const {replace}=setup(running,8080);
 expect(screen.getByText("处理中")).toBeTruthy();
 const panel=screen.getByTestId("task-progress");
 expect(panel.textContent).toContain("等待模型返回复核意见");
 expect(panel.textContent).not.toContain("0 / 0");
 expect(panel.textContent).not.toContain("%");
 expect(within(panel).queryByRole("progressbar")).toBeNull();
 expect(screen.getByRole("button",{name:"停止等待本机模型"})).toBeTruthy();
 expect(screen.queryByRole("button",{name:"停止任务"})).toBeNull();
 expect(screen.queryByText("生成复核建议")).toBeNull();
 assertSaveBlocked();
 replace({...running,inference:null});
 expect(screen.queryByRole("button",{name:"修改草稿"})).toBeNull();
 assertSaveBlocked();
 replace(j);
 expect(screen.getByText("待确认")).toBeTruthy();
 expect(screen.queryByTestId("task-progress")).toBeNull();
});
it("AC07 无计划时只显示当前动作，查看历史版本时不混入新一批进度",async()=>{
 const running:Job={...processing,batch:null,head:{...processing.head,
  progress:{phase:"checking",label:"核对本次材料",completed:0,total:0}}};
 setup(running);
 expect(screen.getByTestId("task-progress").textContent).toContain("核对本次材料");
 expect(screen.queryByRole("progressbar")).toBeNull();
 fireEvent.change(screen.getByLabelText("草稿版本"),{target:{value:"1"}});
 await screen.findByText(/历史版本只读/);
 expect(screen.queryByTestId("task-progress")).toBeNull();
 expect(screen.queryByRole("button",{name:"停止任务"})).toBeNull();
});
it("停止确认沿用同批的逐步更新，提交最新版本，换批须重新确认",async()=>{
 const {api,replace,update}=setup({...processing,batch:null,head:{...processing.head,generation:1}});
 fireEvent.click(screen.getByRole("button",{name:"停止任务"}));
 replace(processing);
 expect(screen.getByRole("button",{name:"确认停止并保留历史"})).toBeTruthy();
 replace({...processing,batch:{...batch,started:5},head:{...processing.head,generation:6}});
 expect(screen.queryByRole("button",{name:"确认停止并保留历史"})).toBeNull();
 fireEvent.click(screen.getByRole("button",{name:"停止任务"}));
 const next:Job={...processing,batch:{...batch,started:5},head:{...processing.head,generation:7}};
 replace(next);
 const stopped:Job={...next,head:{...next.head,generation:8,status:"cancelled"}};
 api.action.mockResolvedValueOnce(stopped);
 fireEvent.click(screen.getByRole("button",{name:"确认停止并保留历史"}));
 await waitFor(()=>expect(update).toHaveBeenCalledWith(stopped));
 expect(api.action).toHaveBeenCalledExactlyOnceWith(next.head,"cancel");
});
it("已确认请求迟到不会改写另一份草稿或为其开放另存",async()=>{
 const {api,replace,update}=setup(staged);
 const delayed=deferred<Job>();api.action.mockReturnValueOnce(delayed.promise);
 checkAll();fireEvent.click(approval());
 expect(firstItem().disabled).toBe(true);
 replace({...staged,sha256:"new",head:{...j.head,revision:3,generation:10}});
 expect(firstItem().disabled).toBe(false);
 await act(async()=>{delayed.resolve(acknowledged);await delayed.promise;});
 expect(update).not.toHaveBeenCalled();expect(firstItem().checked).toBe(false);assertSaveBlocked();
});
it("另一批的确认、迟到的停止和过期历史响应均不得覆盖当前任务",async()=>{
 const {api,replace,update}=setup(staged);
 api.action.mockResolvedValueOnce({...acknowledged,batch:{...batch,digest:"foreign",confirmed:true}});
 checkAll();fireEvent.click(approval());
 await waitFor(()=>expect(approval().disabled).toBe(false));
 expect(update).not.toHaveBeenCalled();assertSaveBlocked();
 const read=deferred<Job>();api.job.mockReturnValueOnce(read.promise);
 fireEvent.change(screen.getByLabelText("草稿版本"),{target:{value:"1"}});
 replace(processing);
 await act(async()=>{read.resolve({...j,head:{...j.head,revision:1}});await read.promise;});
 expect(screen.queryByText(/历史版本只读/)).toBeNull();
 expect(screen.getByRole("button",{name:"停止任务"}).hasAttribute("disabled")).toBe(false);
 const stop=deferred<Job>();api.action.mockReturnValueOnce(stop.promise);
 fireEvent.click(screen.getByRole("button",{name:"停止任务"}));
 fireEvent.click(screen.getByRole("button",{name:"确认停止并保留历史"}));
 replace({...staged,head:{...j.head,id:"other-task"}});
 await act(async()=>{stop.resolve({...processing,head:{...processing.head,status:"cancelled",generation:6}});await stop.promise;});
 expect(update).not.toHaveBeenCalled();expect(screen.queryByText(/确认停止并保留历史/)).toBeNull();
});
it("任务、版本、摘要和核对状态共同绑定另存确认",async()=>{
 const {api,replace}=setup(acknowledged);
 api.prepare.mockResolvedValueOnce({...grant,generation:5,revision:1});
 fireEvent.click(screen.getByRole("button",{name:"另存为"}));
 await waitFor(()=>expect(screen.getByRole("button",{name:"另存为"}).hasAttribute("disabled")).toBe(false));
 expect(screen.queryByRole("dialog")).toBeNull();
 api.prepare.mockResolvedValueOnce({...grant,generation:5});
 fireEvent.click(screen.getByRole("button",{name:"另存为"}));
 await screen.findByRole("dialog");
 replace({...acknowledged,batch});
 assertSaveBlocked();expect(api.confirm).not.toHaveBeenCalled();
});

it("生成新版本期间可停止，迟到的生成结果不会覆盖停止回执",async()=>{
 const job={...staged,head:{...j.head,files:[{name:"例会.txt",size:56,sha256:"input"}]}};
 const {api,replace,update}=setup(job);
 const revise=deferred<Job>();api.revise.mockReturnValueOnce(revise.promise);
 fireEvent.click(screen.getByRole("button",{name:"修改草稿"}));
 fireEvent.click(screen.getByRole("button",{name:"生成新版本"}));
 expect(api.revise).toHaveBeenCalledTimes(1);
 const progress:Job={...processing,head:{...processing.head,generation:9},batch:{...batch,started:7}};
 replace(progress);
 fireEvent.click(screen.getByRole("button",{name:"停止任务"}));
 const latest={...progress,head:{...progress.head,generation:10}};
 replace(latest);
 const cancelled:Job={...latest,head:{...latest.head,status:"cancelled",generation:11}};
 api.action.mockResolvedValueOnce(cancelled);
 fireEvent.click(screen.getByRole("button",{name:"确认停止并保留历史"}));
 await waitFor(()=>expect(update).toHaveBeenCalledWith(cancelled));
 replace(cancelled);
 await act(async()=>{revise.resolve({...staged,head:{...j.head,revision:3,generation:12}});await revise.promise;});
 expect(update).toHaveBeenCalledTimes(1);
 expect(screen.getByText("receipt-review")).toBeTruthy();
});
it("模型待核对或任务已取消时只显示已提交的勾选，不沿用临时选择",()=>{
 const {replace}=setup(staged);
 fireEvent.click(firstItem());
 replace({...staged,inference:{request_id:"review-1",route:"local",model:"default_model",status:"pending",revision:2,fields:{},output:"",error:"",tokens:null,cost_cents:null}});
 expect(firstItem().disabled).toBe(true);
 expect(screen.queryByRole("button",{name:"停止任务"})).toBeNull();
 assertSaveBlocked();
 replace({...staged,head:{...j.head,status:"cancelled",generation:5},can_finalize:false});
 expect(firstItem().checked).toBe(false);expect(firstItem().disabled).toBe(true);
 expect(screen.queryByRole("button",{name:"确认以上检查项"})).toBeNull();
});
it("未执行完不能确认清单，即使输入标志异常也不可另存；无清单的完整批次照常可保存",()=>{
 const {replace}=setup({...staged,batch:{...batch,completed:[]}});
 expect(firstItem().disabled).toBe(true);assertSaveBlocked();
 replace({...staged,batch:{...batch,checklist:[]}});
 expect(screen.queryByRole("checkbox")).toBeNull();
 expect(screen.getByRole("button",{name:"另存为"})).toBeTruthy();
 expect(screen.getByRole("button",{name:"保存到本机成果目录"})).toBeTruthy();
});
it("拒收不同开始版本的停止回执，即使两批使用相同的技能和材料",async()=>{
 const {api,update}=setup(processing);
 api.action.mockResolvedValueOnce({...processing,head:{...processing.head,generation:8,status:"cancelled"},batch:{...batch,started:6}});
 fireEvent.click(screen.getByRole("button",{name:"停止任务"}));
 fireEvent.click(screen.getByRole("button",{name:"确认停止并保留历史"}));
 await waitFor(()=>expect(screen.getByRole("button",{name:"停止任务"}).hasAttribute("disabled")).toBe(false));
 expect(update).not.toHaveBeenCalled();
 expect(screen.getByRole("alert").textContent).toContain("停止结果");
});
it("另存授权失效后不因状态恢复重新弹出，也不能确认过期票据",async()=>{
 const {api,replace}=setup(acknowledged);
 api.prepare.mockResolvedValueOnce({...grant,generation:5});
 fireEvent.click(screen.getByRole("button",{name:"另存为"}));await screen.findByRole("dialog");
 replace({...acknowledged,can_finalize:false});assertSaveBlocked();replace(acknowledged);
 expect(screen.queryByRole("dialog")).toBeNull();
 api.prepare.mockResolvedValueOnce({...grant,generation:5,expires_at:Date.now()-1000});
 fireEvent.click(screen.getByRole("button",{name:"另存为"}));
 await waitFor(()=>expect(screen.getByRole("button",{name:"另存为"}).hasAttribute("disabled")).toBe(false));
 expect(screen.queryByRole("dialog")).toBeNull();expect(api.confirm).not.toHaveBeenCalled();
});

it("缺少草稿摘要时不发起清单确认或另存请求",()=>{
 const {replace}=setup({...staged,sha256:""});
 expect(firstItem().disabled).toBe(true);
 replace({...acknowledged,sha256:""});
 assertSaveBlocked();
});
it("通过桌面 IPC 将清单确认和另存绑定到同一工作区，按钮连点只提交一次",async()=>{
 const api=trial("enterprise-synthetic");
 function Current(){
  const [job,update]=useState(staged);
  return <PreviewView api={api} job={job} skills={[]} update={update} port={null}
    managed={true} refresh={vi.fn()} onSettings={vi.fn()}/>;
 }
 const ipc=vi.mocked(invoke);ipc.mockReset();
 ipc.mockResolvedValueOnce(acknowledged).mockResolvedValueOnce({...grant,generation:5})
    .mockResolvedValueOnce({...acknowledged,head:{...j.head,generation:7,status:"done"},can_finalize:false,
      receipt:{receipt_id:"result-002",target:grant.target,sha256:j.sha256,request_id:grant.id,at:2,revision:2,inputs:[],skill_digest:"abc"}});
 render(<Current/>);
 checkAll();const confirm=approval();fireEvent.click(confirm);fireEvent.click(confirm);
 fireEvent.click(await screen.findByRole("button",{name:"保存到本机成果目录"}));
 await screen.findByRole("dialog");
 fireEvent.click(screen.getByRole("button",{name:"确认另存"}));
 expect(await screen.findByText("result-002")).toBeTruthy();
 expect(ipc.mock.calls).toEqual([
   ["trial_action",{id:j.head.id,generation:4,scope:"enterprise-synthetic",action:"acknowledge"}],
   ["trial_prepare",{id:j.head.id,generation:5,sha:j.sha256,scope:"enterprise-synthetic",internal:true}],
   ["trial_confirm",{ticket:grant.id,scope:"enterprise-synthetic"}],
 ]);
 expect(firstItem().checked).toBe(true);expect(firstItem().disabled).toBe(true);
});

it("修订沿用原生效版本，换用其他技能时清除原版默认内容并保留项目",()=>{
 const job={...j,options:{...j.options,project:"云栖庭院",title:"旧版默认标题"},head:{...j.head,files:[{name:"例会.txt",size:64,sha256:"input"}]}};
 const active={...j.skill!,version:"2.0.0",state:"active",source:"personal",digest:"new"} as import("../lib/skillRuntime").TrialSkill;
 const other={...active,skill_id:"personal-other",name:"新项目会议"};
 const api={...trial("local"),revise:vi.fn(async()=>job)};
 render(<PreviewView api={api} job={job} skills={[active,other]} update={vi.fn()} port={null} managed={false} refresh={vi.fn()} onSettings={vi.fn()}/>);
 fireEvent.click(screen.getByRole("button",{name:"修改草稿"}));
 const selector=screen.getByLabelText(/使用技能/) as HTMLSelectElement;
 expect(selector.selectedOptions[0].text).toContain("本任务 v1.0.0");
 expect(selector.selectedOptions[0].text).not.toContain("2.0.0");
 expect(screen.getByText(/新任务使用 v2.0.0/)).toBeTruthy();
 fireEvent.change(selector,{target:{value:other.skill_id}});
 expect((screen.getByLabelText("会议标题") as HTMLInputElement).value).toBe("");
 expect((screen.getByLabelText("项目") as HTMLInputElement).value).toBe("云栖庭院");
 fireEvent.change(selector,{target:{value:active.skill_id}});
 expect((screen.getByLabelText("会议标题") as HTMLInputElement).value).toBe("旧版默认标题");
});

it("改换项目后清除已越出适用范围的技能，切回时仍需明确选用",()=>{
 const job={...j,options:{...j.options,project:"云栖庭院"},head:{...j.head,files:[{name:"例会.txt",size:56,sha256:"input"}]}};
 const scoped={...j.skill!,project:"云栖庭院",state:"active",source:"personal"} as import("../lib/skillRuntime").TrialSkill;
 const api={...trial("local"),revise:vi.fn()};
 render(<PreviewView api={api} job={job} skills={[scoped]} update={vi.fn()} port={null} managed={false} refresh={vi.fn()} onSettings={vi.fn()}/>);
 fireEvent.click(screen.getByRole("button",{name:"修改草稿"}));
 const project=screen.getByLabelText("项目");
 const generate=screen.getByRole("button",{name:"生成新版本"}) as HTMLButtonElement;
 expect(generate.disabled).toBe(false);
 fireEvent.change(project,{target:{value:"另一个项目"}});
 expect(generate.disabled).toBe(true);
 fireEvent.click(generate);
 expect(api.revise).not.toHaveBeenCalled();
 fireEvent.change(project,{target:{value:"云栖庭院"}});
 expect(generate.disabled).toBe(true);
 const selector=screen.getByLabelText(/使用技能/) as HTMLSelectElement;
 expect(selector.value).toBe("");
 fireEvent.change(selector,{target:{value:scoped.skill_id}});
 expect(generate.disabled).toBe(false);
});

it("AC07A 同一窗口发起复核后可以停止等待，不接收已经停止的迟到建议",async()=>{
 const {api,replace,update}=setup(j,18638);
 let finish!:(value:Job)=>void;
 api.review.mockReturnValueOnce(new Promise(resolve=>{finish=resolve;}));
 fireEvent.click(screen.getByRole("button",{name:"生成复核建议"}));
 fireEvent.click(screen.getByRole("button",{name:"确认发送以上数字"}));
 expect(api.review).toHaveBeenCalledTimes(1);
 const review={request_id:"review-one",status:"pending" as const,route:"local" as const,model:"本机",fields:{},output:"",error:"",tokens:null,cost_cents:null,revision:2};
 const pending:Job={...j,head:{...j.head,generation:5,progress:{phase:"inference",label:"等待模型返回",completed:0,total:0}},inference:review};
 replace(pending);
 const stop=screen.getByRole("button",{name:"停止等待本机模型"}) as HTMLButtonElement;
 expect(stop.disabled).toBe(false);
 const stopped:Job={...j,head:{...j.head,generation:6},inference:{...review,status:"cancelled"}};
 api.action.mockResolvedValueOnce(stopped);
 fireEvent.click(stop);
 await waitFor(()=>expect(update).toHaveBeenCalledWith(stopped));
 expect(api.action).toHaveBeenCalledWith(pending.head,"check_model");
 replace(stopped);
 await act(async()=>{finish({...stopped,inference:{...review,status:"settled",output:"迟到的建议"}});});
 expect(update).toHaveBeenCalledTimes(1);
 expect(screen.queryByText("迟到的建议")).toBeNull();
});

it("AC30B 企业模型说明缺失时保留当前本地成果和原单，不开放换稿或再次发送",async()=>{
 const review={request_id:"old-req",route:"enterprise" as const,model:"intranet-qwen",status:"needs_review" as const,
   revision:2,fields:{action_count:1},tokens:null,cost_cents:null,output:"",error:"原请求状态待复核"};
 const failed={...j,inference:review};
 const api={...trial("trial"),prepare:vi.fn(async()=>grant),review:vi.fn(),action:vi.fn()};
 const node=(value:Job)=><PreviewView api={api} job={value} skills={[]} update={vi.fn()} port={null}
   managed refresh={vi.fn()} onSettings={vi.fn()}/>;
 const page=render(node(failed));
 expect(screen.getByText(/模型说明缺失/)).toBeTruthy();
 expect(screen.queryByText("生成复核建议")).toBeNull();
 expect(screen.queryByText("修改草稿")).toBeNull();
 expect(screen.queryByText("停止任务")).toBeNull();
 expect(screen.getByRole("button",{name:"查询原请求"})).toBeTruthy();
 fireEvent.click(screen.getByRole("button",{name:"另存为"}));
 expect((await screen.findByRole("dialog")).textContent).toContain("费用待核对");
 expect(api.review).not.toHaveBeenCalled();
 expect(api.action).not.toHaveBeenCalled();
 for (const locked of [
    {...failed,unavailable:true},
    {...failed,can_finalize:false},
    {...failed,inference:{...review,route:"local" as const}},
    {...failed,inference:{...review,status:"pending" as const}},
    {...failed,inference:{...review,revision:1}},
 ]){
   page.rerender(node(locked));
   expect(screen.queryByRole("button",{name:"另存为"})).toBeNull();
   expect(screen.queryByRole("dialog")).toBeNull();
 }
 page.rerender(node({...failed,head:{...j.head,status:"done",generation:8},can_finalize:false,
    receipt:{receipt_id:"original-file",target:"原单.docx",sha256:j.sha256,at:1,request_id:"file",inputs:[],revision:2,skill_digest:"a"}}));
 expect(screen.getByText("成果已另存")).toBeTruthy();
 expect(screen.getByText("original-file")).toBeTruthy();
 expect(screen.getByRole("button",{name:"查询原请求"})).toBeTruthy();
 expect(screen.queryByText("另存为")).toBeNull();
});

it("V2-14 结构化内容失效即撤下另存与确认，恢复不能复用旧票据",async()=>{
 const {api,replace}=setup();
 fireEvent.click(screen.getByRole("button",{name:"另存为"}));
 await screen.findByRole("dialog");
 replace({...j,preview:{title:"无法渲染",actions:[{}]}});
 expect(screen.getByText("无法安全预览")).toBeTruthy();
 assertSaveBlocked();
 expect(screen.queryByRole("dialog")).toBeNull();
 replace(j);
 expect(screen.getByRole("button",{name:"另存为"})).toBeTruthy();
 expect(screen.queryByRole("dialog")).toBeNull();
 replace({...j,preview:null});
 assertSaveBlocked();
 expect(api.confirm).not.toHaveBeenCalled();
});

it("V2-14 在途的另存选择若遇到预览故障，后续恢复时也需重新申请",async()=>{
 const {api,replace}=setup();
 let finish!:(value:typeof grant)=>void;
 api.prepare.mockReturnValueOnce(new Promise(resolve=>{finish=resolve;}));
 fireEvent.click(screen.getByRole("button",{name:"另存为"}));
 replace({...j,preview:{invalid:true}});
 replace(j);
 await act(async()=>finish(grant));
 expect(screen.queryByRole("dialog")).toBeNull();
 expect(api.confirm).not.toHaveBeenCalled();
 expect((screen.getByRole("button",{name:"另存为"}) as HTMLButtonElement).disabled).toBe(false);
});

function completeWeekly(){
 const task=weeklyDraft(2);
 const p=task.preview as {pages:{fields:Record<string,string>;photos:string[]}[]};
 p.pages[3].photos=["照片 1","照片 2"];p.pages[3].fields.图片数量="2";
 return task;
}
it("AC27b 从封面打开的周报要两图载入才允许另存，确认前解码失败收回票据",async()=>{
 const {api,replace}=setup();
 const task=completeWeekly();
 api.photos.mockResolvedValueOnce([historicalPhoto,historicalPhoto]);
 api.prepare.mockResolvedValueOnce({...grant,sha256:task.sha256});
 replace(task);
 assertSaveBlocked();
 await waitFor(()=>expect(screen.getByTestId("office-preview").querySelectorAll("img")).toHaveLength(2));
 const [a,b]=Array.from(screen.getByTestId("office-preview").querySelectorAll("img"));
 fireEvent.load(a);assertSaveBlocked();
 fireEvent.load(b);
 fireEvent.click(await screen.findByRole("button",{name:"另存为"}));
 await screen.findByRole("dialog");
 fireEvent.error(b);
 assertSaveBlocked();
 expect(screen.queryByRole("dialog")).toBeNull();
 expect(api.confirm).not.toHaveBeenCalled();
});

it("AC27b 读取周报原图失败时不能另存、确认清单或请求模型",async()=>{
 const {api,replace}=setup(j,18638);
 api.photos.mockRejectedValueOnce("无法读取已核验的图片");
 replace({...completeWeekly(),batch});
 await screen.findByText("无法读取已核验的图片");
 assertSaveBlocked();
 expect(firstItem().disabled).toBe(true);
 expect(screen.queryByRole("button",{name:"生成复核建议"})).toBeNull();
 expect(api.prepare).not.toHaveBeenCalled();
});

it("V2-14 预览失败后恢复时，不沿用故障前未提交的勾选",()=>{
 const {replace}=setup(staged);
 checkAll();
 expect(approval().disabled).toBe(false);
 replace({...staged,preview:{}});
 assertSaveBlocked();
 replace(staged);
 expect(firstItem().checked).toBe(false);
 expect(approval().disabled).toBe(true);
});

it.each([{version:"2.0.0"},{digest:"changed"},{activation_id:"reactivated"}])("AC14B 修订改选另一技能后目录变化 %o，须重选才提交新凭据",async changes=>{
 const job={...j,head:{...j.head,files:[{name:"例会.txt",size:50,sha256:"input"}]}};
 const first={...j.skill!,skill_id:"other-skill",state:"active",source:"personal"} as import("../lib/skillRuntime").TrialSkill;
 const next={...first,...changes};
 vi.mocked(invoke).mockClear().mockResolvedValueOnce(job);
 const api=trial("local");
 const node=(s:typeof first)=><PreviewView api={api} job={job} skills={[s]} update={vi.fn()} port={null} managed={false} refresh={vi.fn()} onSettings={vi.fn()}/>;
 const view=render(node(first));
 fireEvent.click(screen.getByRole("button",{name:"修改草稿"}));
 const selector=screen.getByLabelText(/使用技能/) as HTMLSelectElement;
 fireEvent.change(selector,{target:{value:first.skill_id}});
 const submit=screen.getByRole("button",{name:"生成新版本"}) as HTMLButtonElement;
 expect(submit.disabled).toBe(false);
 view.rerender(node(next));
 expect(submit.disabled).toBe(true);
 expect(selector.value).toBe("");
 expect(screen.getByText(/请重新选择技能/)).toBeTruthy();
 fireEvent.click(submit);
 expect(invoke).not.toHaveBeenCalled();
 fireEvent.change(selector,{target:{value:next.skill_id}});
 expect(submit.disabled).toBe(false);
 await act(async()=>{fireEvent.click(submit);});
 expect(invoke).toHaveBeenCalledWith("trial_revise",expect.objectContaining({request:expect.objectContaining({
   skill_id:next.skill_id,skill_pin:next.activation_id,skill_digest:next.digest,
 })}));
});

it("AC07B 改稿准备时若客户端中断，保留原件和步骤，由用户重新生成",async()=>{
 const job:Job={...j,head:{...j.head,status:"preparing",revision:0,
   files:[{name:"会议.txt",sha256:"abc",size:56}],
   progress:{phase:"planning",label:"等待本机模型",completed:0,total:3}},
   sha256:"",preview:null,can_finalize:false,steps:[{at:1,label:"材料预审通过，向本机模型核对处理方案",revision:0}]};
 const {api,replace}=setup(job);
 expect(screen.getByTestId("task-progress")).toBeTruthy();
 replace({...job,head:{...job.head,status:"interrupted",progress:undefined},error:"上次生成中断，请核对后手动生成。"});
 expect(screen.queryByTestId("task-progress")).toBeNull();
 expect(screen.getByText("已中断")).toBeTruthy();
 expect(screen.getByRole("alert").textContent).toContain("上次生成中断");
 expect(screen.getByText("会议.txt")).toBeTruthy();
 expect(api.revise).not.toHaveBeenCalled();
 expect(screen.queryByRole("button",{name:"另存为"})).toBeNull();
 await act(async()=>{fireEvent.click(screen.getByRole("button",{name:"生成草稿"}));});
 expect(api.revise).toHaveBeenCalledTimes(1);
});
