import {beforeEach, describe, expect, it, vi} from "vitest";
import {act, fireEvent, render, screen, waitFor} from "@testing-library/react";
import {invoke} from "@tauri-apps/api/core";
import App from "../App";
import type {TrialSkill, TrialSkillMatch} from "../lib/skillRuntime";

vi.mock("@tauri-apps/api/core", () => ({invoke: vi.fn()}));
vi.mock("@tauri-apps/api/event", () => ({listen: vi.fn(async () => () => {})}));

const builtin: TrialSkill = {skill_id: "builtin-weekly", name: "项目周报", kind: "weekly", source: "builtin",
  version: "1", state: "active", description: "进度表和照片", title: "", note: "", files: [], license: "测试",
  activation_id: "test", digest: "a".repeat(64), mandatory: false, pinned: false, reason: "", receipt: null};
const personal: TrialSkill = {...builtin, skill_id: "personal-lake", name: "月湖巡查周报", source: "personal"};
const enterprise: TrialSkill = {...builtin, skill_id: "company-a", name: "一部工程周报", source: "enterprise"};
const second = {...enterprise, skill_id: "company-b", name: "二部巡查周报"};
const scored = (pairs: [TrialSkill, number][]): TrialSkillMatch => ({
  candidates: pairs.map(([s, score]) => ({...s, score, name_conflict: false})),
  local_only: true, notice: null
});
const create = vi.fn();
const match = vi.fn<(q: string, p: string) => Promise<TrialSkillMatch>>();
let catalog: TrialSkill[];
beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  localStorage.setItem("rh-trial-loopback-port", "18001");
  catalog = [builtin, personal];
  match.mockReset().mockResolvedValue(scored([[personal, 90], [builtin, 12]]));
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    const data = args as {query: string; project: string; request: unknown};
    switch (command) {
      case "current_identity": return null;
      case "list_trial_skills": return catalog;
      case "match_trial_skills": return match(data.query, data.project);
      case "trial_create":
        create(data.request);
        throw Error("测试已截住创建请求");
      default: return [];
    }
  });
});
async function home() {
  render(<App/>);
  const input = await screen.findByTestId("task-input");
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("list_trial_skills"));
  return input;
}
const type = (input: HTMLElement, value: string) => fireEvent.change(input, {target: {value}});
const enter = (input: HTMLElement) => fireEvent.keyDown(input, {key: "Enter"});
const opener = () => screen.getByTestId("task-skill");
function project(value: string) {
  if (!screen.queryByLabelText("项目")) {
    fireEvent.click(screen.getByLabelText("更多选项"));
    fireEvent.click(screen.getByText("填写项目与参数"));
  }
  type(screen.getByLabelText("项目"), value);
}

describe("工作台技能匹配与提交", () => {
  it.each([false, true])("不等菜单排序，立即回车使用被点名的个人技能，模型开关 %s", async useModel => {
    const input = await home();
    if (useModel) fireEvent.click(screen.getByText("本机模型"));
    type(input, "请用月湖巡查周报整理材料");
    enter(input);
    await screen.findByTestId("task-error");
    expect(create).toHaveBeenCalledWith(expect.objectContaining({
      skill_id: personal.skill_id, model_port: useModel ? 18001 : null
    }));
    expect(match).not.toHaveBeenCalled();
    expect(opener().textContent).toContain(personal.name);
  });

  it("两种企业技能都适用时立即按当前任务的得分选择，不取目录第一项", async () => {
    catalog = [enterprise, second];
    match.mockResolvedValue(scored([[enterprise, 12], [second, 60]]));
    const input = await home();
    type(input, "二部周报");
    enter(input);
    await screen.findByTestId("task-error");
    expect(match).toHaveBeenCalledWith("二部周报", "");
    expect(create).toHaveBeenCalledWith(expect.objectContaining({skill_id: second.skill_id}));
  });

  it("同分时要求选择，已明确选择的来源优先于任务中的另一技能名", async () => {
    match.mockResolvedValue(scored([[builtin, 12], [personal, 12]]));
    const input = await home();
    type(input, "进度周报");
    enter(input);
    expect((await screen.findByTestId("task-error")).textContent).toContain("选择");
    expect(create).not.toHaveBeenCalled();
    fireEvent.click(opener());
    fireEvent.click(screen.getByText("个人 · 1"));
    type(input, builtin.name);
    enter(input);
    await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({skill_id: personal.skill_id})));
  });

  it("点名跨项目、停用的技能时不退回内置，菜单只显示当前生效项", async () => {
    catalog = [builtin, {...personal, project: "月湖"}, {...enterprise, state: "disabled"}];
    const input = await home();
    project("新城");
    for (const name of [personal.name, enterprise.name]) {
      type(input, name);
      enter(input);
      expect((await screen.findByTestId("task-error")).textContent).toContain("选择");
      expect(create).not.toHaveBeenCalled();
    }
    fireEvent.click(opener());
    expect(screen.queryByText(personal.name, {selector: "button span"})).toBeNull();
    expect(screen.queryByText(enterprise.name, {selector: "button span"})).toBeNull();
    fireEvent.click(opener());
    project("月湖");
    type(input, personal.name);
    enter(input);
    await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({skill_id: personal.skill_id})));
  });

  it("提交匹配等待期间切换项目，旧项目的高分结果不能创建任务或改变当前选择", async () => {
    catalog = [builtin, {...personal, project: "月湖"}];
    let finish!: (v: TrialSkillMatch) => void;
    match.mockReturnValue(new Promise(resolve => { finish = resolve; }));
    const input = await home();
    project("月湖");
    type(input, "巡查进度");
    enter(input);
    expect(match).toHaveBeenCalledWith("巡查进度", "月湖");
    project("新城");
    await act(async () => finish(scored([[personal, 99], [builtin, 15]])));
    expect(create).not.toHaveBeenCalled();
    expect(opener().textContent).toContain(builtin.name);
  });

  it("匹配进行中再次回车不重复查询，刷新目录后停用的旧候选不能提交", async () => {
    let finish!: (v: TrialSkillMatch) => void;
    match.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
    const input = await home();
    type(input, "巡查进度");
    enter(input);
    enter(input);
    expect(match).toHaveBeenCalledTimes(1);
    catalog = [builtin, {...personal, state: "disabled"}];
    fireEvent.focus(window);
    await waitFor(() => expect(opener().textContent).toBe(builtin.name));
    await act(async () => finish(scored([[personal, 99], [builtin, 15]])));
    expect(create).not.toHaveBeenCalled();
    expect((await screen.findByTestId("task-error")).textContent).toContain("技能列表");
    expect((input as HTMLTextAreaElement).value).toBe("巡查进度");
  });

  it("宿主无法核验时保留草稿，用户确认后可重试", async () => {
    match.mockRejectedValueOnce(new Error("未能核验技能包"));
    const input = await home();
    type(input, "巡查进度");
    enter(input);
    expect((await screen.findByTestId("task-error")).textContent).toContain("未能核验技能包");
    expect(create).not.toHaveBeenCalled();
    expect((input as HTMLTextAreaElement).value).toBe("巡查进度");
    enter(input);
    await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({skill_id: personal.skill_id})));
  });

  it("晚到的菜单建议不能覆盖新项目的匹配结果", async () => {
    let finish!: (v: TrialSkillMatch) => void;
    match.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }))
      .mockResolvedValue(scored([[builtin, 60], [personal, 12]]));
    const input = await home();
    project("月湖");
    type(input, "巡查进度");
    await waitFor(() => expect(match).toHaveBeenCalledWith("巡查进度", "月湖"));
    project("新城");
    await waitFor(() => expect(opener().textContent).toBe(builtin.name));
    await act(async () => finish(scored([[personal, 99], [builtin, 15]])));
    expect(opener().textContent).toBe(builtin.name);
    expect(create).not.toHaveBeenCalled();
  });

  it("技能页选用后关闭菜单不会提交，填写样例后保留选定的企业技能", async () => {
    catalog = [builtin, enterprise, second];
    await home();
    fireEvent.click(screen.getByTestId("nav-skills"));
    fireEvent.click(await screen.findByTestId("use-" + second.skill_id));
    expect(opener().textContent).toBe(second.name);
    fireEvent.click(opener());
    fireEvent.keyDown(document, {key: "Escape"});
    expect(opener().getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(screen.getByLabelText("试用样例"));
    fireEvent.click(screen.getByText("项目周报"));
    const input = await screen.findByDisplayValue("整理项目周报");
    expect(create).not.toHaveBeenCalled();
    enter(input);
    await screen.findByTestId("task-error");
    expect(create).toHaveBeenCalledWith(expect.objectContaining({skill_id: second.skill_id}));
  });
});
