import {it,expect,vi} from "vitest";
import {fireEvent,render,screen,waitFor} from "@testing-library/react";
import {blankOptions,trial,type Job} from "../lib/trial";
import PreviewView from "./PreviewView";
const j:Job={head:{id:"existing",title:"整理工程例会",project:"云栖庭院",files:[],skill_name:"会议纪要",created_at:1,updated_at:1,status:"review",revision:2,generation:4},
  extension:"docx",skill:{name:"会议纪要",kind:"minutes",skill_id:"builtin-minutes",title:"",note:"",digest:"sha256:abc",activation_id:"a",version:"1.0.0"},options:blankOptions(),
  preview:{title:"工程例会",decisions:["下周进场"],actions:[{index:1,text:"安排丈量",owner:"待补",due:"待补",source_quote:"安排丈量"}]},sha256:"digest",can_finalize:true,steps:[],receipt:null,inference:null,approved_fields:{action_count:1},warnings:[],error:""};
const grant={id:"once",revision:2,generation:4,sha256:"digest",task_id:"existing",target:"试用.docx",bytes:1202,expires_at:Date.now()+50000};
it("请求记录标明本次模型路由，供查单核对",()=>{
 setup({...j,inference:{request_id:"review-one",route:"enterprise",model:"local-llama",revision:2,status:"settled",fields:{action_count:1},tokens:12,output:"核对一项",error:"",cost_cents:100}});
 expect(screen.getByText("local-llama")).toBeTruthy();
});
function setup(job=j){
 const api={...trial("local"),prepare:vi.fn(async()=>grant),confirm:vi.fn(async()=>({...j,head:{...j.head,status:"done" as const},receipt:{receipt_id:"local-proof",target:"试用.docx",sha256:j.sha256,request_id:"once",at:2,revision:2,inputs:[],skill_digest:"abc"}})),job:vi.fn(async()=>({...j,head:{...j.head,revision:1},can_finalize:false,sha256:"old"})),review:vi.fn(async()=>j)};
 const update=vi.fn();
 function node(value:Job){return <PreviewView api={api} job={value} skills={[]} update={update} port={null} managed={false} refresh={vi.fn()} onSettings={vi.fn()}/>;}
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
});
it("AC09B 迟到的旧确认随新版本清空",async()=>{
 const {replace}=setup();fireEvent.click(screen.getByRole("button",{name:"另存为"}));
 await screen.findByRole("dialog");
 replace({...j,head:{...j.head,revision:3,generation:5},sha256:"changed"});
 expect(screen.queryByRole("dialog")).toBeNull();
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
it("完成页保留实际回执和 SHA-256",()=>{
 setup({...j,head:{...j.head,status:"done"},can_finalize:false,receipt:{receipt_id:"local-proof",target:"最终稿.docx",sha256:"actual-sha",at:2,request_id:"once",inputs:[],revision:2,skill_digest:"abc"}});
 expect(screen.getByText("local-proof")).toBeTruthy();
 expect(screen.getByText("actual-sha")).toBeTruthy();
});
