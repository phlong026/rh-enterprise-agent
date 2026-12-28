import { beforeEach, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import ScheduleView from "./ScheduleView";

vi.mock("@tauri-apps/api/core",()=>({invoke:vi.fn()}));
const snapshot={
  jobs:[{id:7,tool:"task_status",slot:"09:15",next:"2026-12-29 09:15",enabled:true}],
  grants:[{tool:"task_status",until:"2027-01-27 09:15"}],
  history:[{id:9,tool:"task_status",source:"timer",state:"missed",at:"2026-12-28 09:15",detail:"错过时段，未补跑"}],
};
beforeEach(()=>{
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockResolvedValue(snapshot);
});
it("展示来源、下次运行和错过时段，只为已授权工具开放新建与立即查看",async()=>{
  render(<ScheduleView/>);
  await screen.findByText("2026-12-29 09:15");
  expect(screen.getByText("错过时段，未补跑")).toBeTruthy();
  expect(screen.getByText("每日计划")).toBeTruthy();
  expect(screen.getByRole("button",{name:"查看关联草稿数"}).hasAttribute("disabled")).toBe(true);
  fireEvent.click(screen.getByRole("button",{name:"查看任务状态"}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_probe",{scope:"local",tool:"task_status"}));
  fireEvent.change(screen.getByLabelText("每日时间"),{target:{value:"17:30"}});
  fireEvent.click(screen.getByRole("button",{name:"添加计划"}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_create",{scope:"local",tool:"task_status",slot:"17:30"}));
});
it("授权按工具分开，暂停和删除需要明确动作",async()=>{
  render(<ScheduleView/>);
  fireEvent.click(await screen.findByRole("button",{name:"授权关联草稿数 30 天"}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_grant",{scope:"local",tool:"recent_drafts",enabled:true}));
  fireEvent.click(screen.getByRole("button",{name:"暂停"}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_update",{scope:"local",id:7,action:"pause"}));
  fireEvent.click(screen.getByRole("button",{name:"删除"}));
  expect(invoke).not.toHaveBeenCalledWith("schedule_update",{scope:"local",id:7,action:"delete"});
  fireEvent.click(screen.getByRole("button",{name:"确认删除"}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_update",{scope:"local",id:7,action:"delete"}));
});
it("关闭权限时显示真实提示，不渲染示例记录",async()=>{
  vi.mocked(invoke).mockRejectedValue("工作区或岗位权限已变更，请刷新或重新配对");
  render(<ScheduleView/>);
  expect(await screen.findByText("工作区或岗位权限已变更，请刷新或重新配对")).toBeTruthy();
  expect(screen.queryByRole("button",{name:"添加计划"})).toBeNull();
});

it("受管身份缺少会话或处于离线时不触发读取，也不保留切换前的回执", async()=>{
  const view=render(<ScheduleView />);
  await screen.findByText("2026-12-29 09:15");
  const calls=vi.mocked(invoke).mock.calls.length;
  view.rerender(<ScheduleView managed />);
  expect(screen.queryByText("2026-12-29 09:15")).toBeNull();
  expect(screen.getByText(/重新配对/)).toBeTruthy();
  view.rerender(<ScheduleView managed scope="offline-session" offline />);
  expect(screen.getByText(/离线时/)).toBeTruthy();
  expect(vi.mocked(invoke).mock.calls.length).toBe(calls);
});

it("企业工具默认关闭，岗位放行后仍需员工按工具授权，操作绑定会话",async()=>{
  const denied={available:[],grants:[],jobs:[],history:[]};
  const allowed={...denied,available:["task_status"]};
  vi.mocked(invoke).mockResolvedValueOnce(denied).mockResolvedValueOnce(allowed)
    .mockResolvedValue({...snapshot,available:allowed.available});
  render(<ScheduleView managed scope="field" />);
  expect(await screen.findByText(/管理员尚未开放/)).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith("schedule_state",{scope:"field"});
  expect(screen.queryByRole("button",{name:"添加计划"})).toBeNull();
  fireEvent.click(screen.getByRole("button",{name:"刷新"}));
  const grant=await screen.findByRole("button",{name:"本次配对授权任务状态"});
  expect(screen.queryByText("关联草稿数")).toBeNull();
  expect(screen.getByRole("button",{name:"查看任务状态"}).hasAttribute("disabled")).toBe(true);
  fireEvent.click(grant);
  await screen.findByText("2026-12-29 09:15");
  expect(invoke).toHaveBeenCalledWith("schedule_grant",{scope:"field",tool:"task_status",enabled:true});
  fireEvent.click(screen.getByRole("button",{name:"查看任务状态"}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_probe",{scope:"field",tool:"task_status"}));
  fireEvent.click(screen.getByRole("button",{name:"添加计划"}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_create",{scope:"field",tool:"task_status",slot:"09:00"}));
  fireEvent.click(screen.getByRole("button",{name:"暂停"}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_update",{scope:"field",id:7,action:"pause"}));
});

it("切换配对后忽略前一账号的迟到结果，撤权后清空统计和提示",async()=>{
  let deliver!: (value: unknown) => void;
  vi.mocked(invoke).mockReturnValueOnce(new Promise(resolve=>{deliver=resolve}))
    .mockResolvedValue({...snapshot,available:["task_status"]});
  const view=render(<ScheduleView managed scope="alice" />);
  view.rerender(<ScheduleView managed scope="bob" />);
  await screen.findByText("2026-12-29 09:15");
  expect(invoke).toHaveBeenLastCalledWith("schedule_state",{scope:"bob"});
  deliver({...snapshot,available:["task_status"],history:[{...snapshot.history[0],detail:"前一账号的汇总"}]});
  fireEvent.click(screen.getByRole("button",{name:"查看任务状态"}));
  await screen.findByRole("status");
  expect(screen.queryByText("前一账号的汇总")).toBeNull();
  vi.mocked(invoke).mockRejectedValueOnce("企业策略已变更，请重新配对");
  fireEvent.click(screen.getByRole("button",{name:"暂停"}));
  expect(await screen.findByRole("alert")).toBeTruthy();
  expect(screen.queryByText("2026-12-29 09:15")).toBeNull();
  expect(screen.queryByText("错过时段，未补跑")).toBeNull();
});

it("下一时段跨过本次配对的有效期时提示重新授权",async()=>{
  vi.mocked(invoke).mockResolvedValue({...snapshot,available:["task_status"],
    grants:[{tool:"task_status",until:"2026-12-28 09:30"}]});
  render(<ScheduleView managed scope="field" />);
  expect(await screen.findByText(/需在计划时间前重新配对并授权/)).toBeTruthy();
});

it("已暂停计划恢复时带原记录编号，记录过滤保留待核对项",async()=>{
  vi.mocked(invoke).mockResolvedValue({
    ...snapshot, jobs:[{...snapshot.jobs[0],enabled:false}],
    history:[...snapshot.history,{...snapshot.history[0],id:10,state:"done",detail:"已完成的汇总"}],
  });
  render(<ScheduleView />);
  fireEvent.click(await screen.findByRole("button",{name:"恢复"}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_update",{scope:"local",id:7,action:"resume"}));
  fireEvent.click(screen.getByRole("checkbox",{name:"仅看待处理"}));
  expect(screen.queryByText("已完成的汇总")).toBeNull();
  expect(screen.getByText("错过时段，未补跑")).toBeTruthy();
});
