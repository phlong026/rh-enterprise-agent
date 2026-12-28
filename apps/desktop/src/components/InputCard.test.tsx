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
const upgraded = {...personal, version: "2", digest: "b".repeat(64), activation_id: "activation-v2"};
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
  await waitFor(() => expect((screen.getByLabelText("试用样例") as HTMLButtonElement).disabled).toBe(false));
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
  it("选用个人 v1 后在技能中心升级同一编号，返回草稿必须先重选 v2", async () => {
    catalog = [builtin, personal, {...upgraded, state: "installed", activation_id: ""}];
    const previous = vi.mocked(invoke).getMockImplementation()!;
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd !== "activate_trial_skill") return previous(cmd, args);
      catalog = [builtin, {...personal, state: "standby"}, upgraded];
      return catalog;
    });
    const input = await home();
    type(input, "请沿用已确认的整理流程");
    fireEvent.click(opener());
    fireEvent.click(screen.getByText("个人 · 1"));
    fireEvent.click(screen.getByTestId("nav-skills"));
    fireEvent.click(await screen.findByTestId("tab-personal"));
    fireEvent.click(await screen.findByRole("button", {name: "升级到 2"}));
    fireEvent.click(await screen.findByTestId("confirm-version"));
    await screen.findByText(/已生效，当前使用 v2/);
    fireEvent.click(screen.getByTestId("nav-home"));
    const saved = await screen.findByDisplayValue("请沿用已确认的整理流程");
    enter(saved);
    expect((await screen.findByTestId("task-error")).textContent).toContain("重新选择");
    expect(create).not.toHaveBeenCalled();
    expect(opener().textContent).toContain("版本已变");
    expect(opener().textContent).toContain("v1");
    fireEvent.click(opener());
    expect(screen.getByText("个人 · 2").closest("button")?.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(screen.getByText("个人 · 2"));
    expect(opener().textContent).toContain("v2");
    fireEvent.click(screen.getByText("本机模型"));
    enter(saved);
    await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({
      skill_id: upgraded.skill_id, skill_pin: upgraded.activation_id, skill_digest: upgraded.digest, model_port: 18001,
    })));
  });

  it("移出项目范围会取消原选择，回到原项目也不自动恢复旧回执", async () => {
    catalog = [builtin, {...personal, project: "月湖", activation_id: "lake"}];
    const input = await home();
    project("月湖");
    fireEvent.click(opener());
    fireEvent.click(screen.getByText("个人 · 1"));
    expect(opener().textContent).toContain("v1");
    project("新城");
    expect(opener().textContent).toBe("本地技能");
    project("月湖");
    expect(opener().textContent).toBe("本地技能");
    type(input, "普通待办");
    enter(input);
    await screen.findByTestId("task-error");
    expect(create).toHaveBeenCalledWith(expect.objectContaining({skill_id: ""}));
    expect(create.mock.calls[0][0].skill_pin).toBeFalsy();
    expect(create.mock.calls[0][0].skill_digest).toBeFalsy();
  });

  it("试用样例保留当时的回执，同版本重新生效也不能自动换用或再填样例", async () => {
    catalog = [personal];
    await home();
    fireEvent.click(screen.getByLabelText("试用样例"));
    fireEvent.click(screen.getByText("项目周报"));
    const saved = await screen.findByDisplayValue("整理项目周报");
    catalog = [{...personal, activation_id: "new-receipt"}];
    await act(async () => { fireEvent.focus(window); });
    enter(saved);
    expect((await screen.findByTestId("task-error")).textContent).toContain("重新选择");
    expect(create).not.toHaveBeenCalled();
    fireEvent.click(screen.getByLabelText("试用样例"));
    fireEvent.click(screen.getByText("项目周报"));
    expect(vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === "sample_attachments")).toHaveLength(1);
    fireEvent.click(opener());
    fireEvent.click(screen.getByText("自动匹配"));
    enter(saved);
    await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({
      skill_id: personal.skill_id, skill_pin: "new-receipt", skill_digest: personal.digest,
    })));
  });

  it("样例读取期间换版时不覆盖草稿，提示核对后重选", async () => {
    catalog = [personal];
    let finish!: () => void;
    const pending = new Promise<never[]>(resolve => { finish = () => resolve([]); });
    const previous = vi.mocked(invoke).getMockImplementation()!;
    vi.mocked(invoke).mockImplementation(async (cmd, args) =>
      cmd === "sample_attachments" ? pending : previous(cmd, args));
    const input = await home();
    type(input, "先保留我写的任务");
    fireEvent.click(screen.getByLabelText("试用样例"));
    fireEvent.click(screen.getByText("项目周报"));
    catalog = [upgraded];
    await act(async () => { fireEvent.focus(window); });
    await act(async () => finish());
    expect((input as HTMLTextAreaElement).value).toBe("先保留我写的任务");
    expect(screen.queryByTestId("task-error")?.textContent).toContain("重新选择样例");
    expect(create).not.toHaveBeenCalled();
  });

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
    expect(opener().textContent).toContain(second.name);
    expect(opener().textContent).toContain("v" + second.version);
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

it.each([false,true])("读取样例期间重新聚焦，仅在可用技能签发信息未变且没有新增同名候选时完成填入，新增同名 %s",async conflict=>{
  catalog=[builtin];
  let finish!:()=>void;
  const request=new Promise<never[]>(r=>{finish=()=>r([]);});
  const previous=vi.mocked(invoke).getMockImplementation()!;
  vi.mocked(invoke).mockImplementation(async(cmd,args)=>cmd==="sample_attachments"?request:previous(cmd,args));
  const input=await home();
  fireEvent.click(screen.getByLabelText("试用样例"));
  fireEvent.click(screen.getByText("项目周报"));
  expect(invoke).toHaveBeenCalledWith("sample_attachments",expect.objectContaining({example:"C"}));
  catalog=conflict?[{...builtin},{...personal,name:builtin.name}]:[{...builtin}];
  await act(async()=>{fireEvent.focus(window);});
  await act(async()=>finish());
  expect((input as HTMLTextAreaElement).value).toBe(conflict?"":"整理项目周报");
  expect(!!screen.queryByTestId("task-error")).toBe(conflict);
  expect(create).not.toHaveBeenCalled();
});
