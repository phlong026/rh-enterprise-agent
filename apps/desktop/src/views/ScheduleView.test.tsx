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
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_probe",{tool:"task_status"}));
  fireEvent.change(screen.getByLabelText("每日时间"),{target:{value:"17:30"}});
  fireEvent.click(screen.getByRole("button",{name:"添加计划"}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_create",{tool:"task_status",slot:"17:30"}));
});
it("授权按工具分开，暂停和删除需要明确动作",async()=>{
  render(<ScheduleView/>);
  fireEvent.click(await screen.findByRole("button",{name:"授权关联草稿数 30 天"}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_grant",{tool:"recent_drafts",enabled:true}));
  fireEvent.click(screen.getByRole("button",{name:"暂停"}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_update",{id:7,action:"pause"}));
  fireEvent.click(screen.getByRole("button",{name:"删除"}));
  expect(invoke).not.toHaveBeenCalledWith("schedule_update",{id:7,action:"delete"});
  fireEvent.click(screen.getByRole("button",{name:"确认删除"}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_update",{id:7,action:"delete"}));
});
it("关闭权限时显示真实提示，不渲染示例记录",async()=>{
  vi.mocked(invoke).mockRejectedValue("仅本机身份可管理只读计划");
  render(<ScheduleView/>);
  expect(await screen.findByText("仅本机身份可管理只读计划")).toBeTruthy();
  expect(screen.queryByRole("button",{name:"添加计划"})).toBeNull();
});

it("受管身份不读取本机计划，也不保留切换前的回执", async()=>{
  const view=render(<ScheduleView />);
  await screen.findByText("2026-12-29 09:15");
  const calls=vi.mocked(invoke).mock.calls.length;
  view.rerender(<ScheduleView managed />);
  expect(screen.queryByText("2026-12-29 09:15")).toBeNull();
  expect(screen.getByText(/企业身份时/)).toBeTruthy();
  expect(vi.mocked(invoke).mock.calls.length).toBe(calls);
});

it("已暂停计划恢复时带原记录编号，记录过滤保留待核对项",async()=>{
  vi.mocked(invoke).mockResolvedValue({
    ...snapshot, jobs:[{...snapshot.jobs[0],enabled:false}],
    history:[...snapshot.history,{...snapshot.history[0],id:10,state:"done",detail:"已完成的汇总"}],
  });
  render(<ScheduleView />);
  fireEvent.click(await screen.findByRole("button",{name:"恢复"}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith("schedule_update",{id:7,action:"resume"}));
  fireEvent.click(screen.getByRole("checkbox",{name:"仅看待处理"}));
  expect(screen.queryByText("已完成的汇总")).toBeNull();
  expect(screen.getByText("错过时段，未补跑")).toBeTruthy();
});
