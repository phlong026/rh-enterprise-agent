import {beforeEach, expect, it, vi} from "vitest";
import {act, fireEvent, render, screen, waitFor} from "@testing-library/react";
import {invoke} from "@tauri-apps/api/core";
import App from "./App";
import type {TrialSkill} from "./lib/skillRuntime";

vi.mock("@tauri-apps/api/core", () => ({invoke: vi.fn()}));
vi.mock("@tauri-apps/api/event", () => ({listen: vi.fn(async () => () => {})}));

const weekly: TrialSkill = {skill_id:"builtin-weekly", name:"项目周报", kind:"weekly", source:"builtin",
  version:"1", state:"active", description:"进度表与照片", title:"", note:"", files:[], license:"内置",
  activation_id:"compiled-weekly-v1", digest:"a".repeat(64), mandatory:false, pinned:false, reason:"", receipt:null};
const minutes: TrialSkill = {...weekly,skill_id:"builtin-minutes", name:"会议纪要",kind:"minutes", activation_id:"compiled-minutes-v1"};
const pref = {memory_id:"mem",key:"format",scope:"project",value:"pptx",revision:"r-1",source:"用户在本机确认",effective:true,expires_at:null};
const selected = {project:"甲项目",revision:pref.revision};
const calls = vi.fn();
let active:typeof pref|null;
let check: (project:string,rev?:string)=>Promise<unknown>;

function snapshot(project:string,revision?:string) {
  const current=project===selected.project?active:null;
  return {project,access:{memory:true,library:false,formats:["pptx","docx"]},sources:[],hits:[],invalidated:0,
    applied_skill:current?.revision===revision&&current?.effective?weekly.skill_id:null,memories:current?[current]:[]};
}
beforeEach(()=>{
  vi.clearAllMocks();localStorage.clear();active=pref;
  check=async(project,revision)=>snapshot(project,revision);
  vi.mocked(invoke).mockImplementation(async(command,args)=>{
    const p=args as {project:string;useRevision?:string;request:unknown};
    switch(command){
      case "current_identity":return null;
      case "list_trial_skills":return [weekly,minutes];
      case "list_trial_projects":return ["甲项目","乙项目"].map(name=>({name,tasks:0,updated_at:1}));
      case "list_project_library":return check(p.project,p.useRevision);
      case "remove_project_memory":active=null;return snapshot(p.project);
      case "search_trial_jobs":return {hits:[],next_offset:null,notice:null};
      case "match_trial_skills":return {candidates:[],notice:null,local_only:true};
      case "trial_create":calls(p.request);throw Error("已捕获请求");
      default:return [];
    }
  });
});

const click=(id:string)=>fireEvent.click(screen.getByTestId(id));
const type=(element:HTMLElement,value:string)=>fireEvent.change(element,{target:{value}});
async function usePreference(){
  render(<App/>);
  await screen.findByTestId("task-input");
  click("nav-projects");
  fireEvent.click(await screen.findByRole("button",{name:"按偏好新建"}));
  const input=await screen.findByTestId("task-input") as HTMLTextAreaElement;
  expect(screen.getByTestId("task-skill").textContent).toContain("项目周报");
  type(input,"保留我的任务描述");
  return input;
}
async function manual(){
  click("task-skill");
  fireEvent.click(screen.getByRole("button",{name:/会议纪要.*内置/}));
  click("send-task");
  await waitFor(()=>expect(calls).toHaveBeenCalledTimes(1));
  expect(calls.mock.calls[0][0]).toMatchObject({skill_id:minutes.skill_id,skill_pin:minutes.activation_id});
  expect(calls.mock.calls[0][0].preference).toBeUndefined();
}

it("AC38A 按偏好选用后提交携带项目、偏好版本和生效回执",async()=>{
  await usePreference();click("send-task");
  await waitFor(()=>expect(calls).toHaveBeenCalledTimes(1));
  expect(invoke).toHaveBeenCalledWith("list_project_library",{
    scope:"local",project:selected.project,query:"",useRevision:pref.revision,preferenceOnly:true});
  expect(calls.mock.calls[0][0]).toMatchObject({preference:selected,skill_id:weekly.skill_id,
    skill_pin:weekly.activation_id,skill_digest:weekly.digest,options:{project:selected.project}});
});

it("AC38B 在项目列表换项目后旧偏好不能作为通用内置技能保留，须主动重选",async()=>{
  await usePreference();click("nav-projects");
  fireEvent.click(await screen.findByText("乙项目"));
  fireEvent.click(screen.getByRole("button",{name:"新建任务"}));
  const input=await screen.findByTestId("task-input") as HTMLTextAreaElement;
  expect(input.value).toBe("保留我的任务描述");
  expect(screen.getByTestId("task-skill").textContent).not.toContain("项目周报");
  type(input,"请做项目周报");
  fireEvent.keyDown(input,{key:"Enter"});
  expect(await screen.findByText(/偏好.*重新选择/)).toBeTruthy();
  expect(calls).not.toHaveBeenCalled();
  await manual();
});

it("AC38B 在首页改项目和再改回去都不能恢复旧偏好，员工主动选择通用技能仍保留",async()=>{
  const input=await usePreference();
  if(!screen.queryByLabelText("项目")){
    fireEvent.click(screen.getByLabelText("更多选项"));
    fireEvent.click(screen.getByText("填写项目与参数"));
  }
  type(screen.getByLabelText("项目"),"乙项目");
  type(screen.getByLabelText("项目"),"甲项目");
  expect(screen.getByTestId("task-skill").textContent).not.toContain("项目周报");
  fireEvent.keyDown(input,{key:"Enter"});
  expect(calls).not.toHaveBeenCalled();
  click("task-skill");fireEvent.click(screen.getByRole("button",{name:/项目周报.*内置/}));
  type(screen.getByLabelText("项目"),"乙项目");
  click("send-task");
  await waitFor(()=>expect(calls).toHaveBeenCalledTimes(1));
  expect(calls.mock.calls[0][0]).toMatchObject({skill_id:weekly.skill_id,options:{project:"乙项目"}});
  expect(calls.mock.calls[0][0].preference).toBeUndefined();
});

it("AC38B 删除偏好后返回已有草稿时移除偏好，不能根据原文自动补回",async()=>{
  await usePreference();click("nav-projects");
  fireEvent.click(await screen.findByRole("button",{name:"删除记忆"}));
  fireEvent.click(screen.getByRole("button",{name:"确认删除"}));
  await screen.findByText("记忆已删除");
  click("nav-home");
  await waitFor(()=>expect(screen.getByTestId("task-skill").textContent).not.toContain("项目周报"));
  click("send-task");
  expect(calls).not.toHaveBeenCalled();
  await manual();
});

it("AC38B 提交时原偏好被覆盖，即使同一技能仍生效也阻止提交",async()=>{
  const input=await usePreference();
  active={...pref,revision:"r-2"};
  click("send-task");
  await screen.findByText(/偏好.*重新选择/);
  expect(calls).not.toHaveBeenCalled();
  expect(input.value).toBe("保留我的任务描述");
  await manual();
});

it("AC38B 提交前复核仍在等待时离开当前项目，迟到的成功不能创建任务",async()=>{
  await usePreference();
  let finish!:(row:unknown)=>void;
  const pending=new Promise<unknown>(resolve=>{finish=resolve;});
  const wait=vi.fn(()=>pending);
  check=wait;
  click("send-task");
  await waitFor(()=>expect(wait).toHaveBeenCalled());
  click("nav-projects");
  await act(async()=>{finish(snapshot("甲项目","r-1"));});
  expect(calls).not.toHaveBeenCalled();
  expect(screen.getByTestId("nav-projects").getAttribute("aria-current")).toBe("page");
});

it("AC38B 复核通过后偏好刚好被删除，宿主拒绝领取材料时清除原选择",async()=>{
  const input=await usePreference();
  calls.mockImplementationOnce(()=>{active=null;throw Error("资料或偏好已经变化，请刷新后重新确认");});
  click("send-task");
  await waitFor(()=>expect(screen.getByTestId("task-skill").textContent).not.toContain("项目周报"));
  expect(input.value).toBe("保留我的任务描述");
  click("send-task");
  expect(calls).toHaveBeenCalledTimes(1);
});

it("AC38B 复核失败时不提交，仍可手选获准技能",async()=>{
  await usePreference();
  check=async()=>{throw Error("企业授权已变化");};
  click("send-task");
  await screen.findByText(/无法核验项目偏好/);
  expect(calls).not.toHaveBeenCalled();
  await manual();
});

it("AC38B 重新聚焦时迟到的失效结果不能清除员工新选的技能",async()=>{
  await usePreference();
  let finish!:(row:unknown)=>void;
  const wait=vi.fn(()=>new Promise<unknown>(resolve=>{finish=resolve;}));
  check=wait;
  fireEvent.focus(window);
  await waitFor(()=>expect(wait).toHaveBeenCalled());
  click("task-skill");
  fireEvent.click(screen.getByRole("button",{name:/会议纪要.*内置/}));
  await act(async()=>{finish(snapshot("乙项目"));});
  expect(screen.getByTestId("task-skill").textContent).toContain("会议纪要");
  click("send-task");
  await waitFor(()=>expect(calls).toHaveBeenCalledTimes(1));
  expect(calls.mock.calls[0][0].preference).toBeUndefined();
});

it("AC38B 从样例切换到其他项目不会把偏好转成手选技能或替换原文",async()=>{
  const input=await usePreference();
  fireEvent.click(screen.getByLabelText("试用样例"));
  fireEvent.click(screen.getByRole("button",{name:/项目周报.*六页演示稿/}));
  await screen.findByText(/样例属于其他项目/);
  expect(input.value).toBe("保留我的任务描述");
  expect(invoke).not.toHaveBeenCalledWith("sample_attachments",expect.anything());
});
