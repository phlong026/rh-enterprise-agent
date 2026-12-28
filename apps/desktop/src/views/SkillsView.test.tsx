import { beforeEach, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import type { TrialSkill } from "../lib/skillRuntime";
import SkillsView from "./SkillsView";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const active: TrialSkill = {
  skill_id: "builtin-weekly", name: "项目周报", source: "builtin", kind: "weekly",
  version: "1.0.0", digest: "d1", state: "active", mandatory: false, pinned: false,
  files: [], title: "", note: "", description: "整理进度", license: "随应用内置",
  receipt: null, reason: "", activation_id: "a1",
};
const personal: TrialSkill = {
  ...active, skill_id: "personal-work", source: "personal", state: "installed",
  digest: "d2", license: "内部自用", files: [["SKILL.md", 30]], activation_id: "",
};
const mandatory: TrialSkill = {
  ...active, skill_id: "s-minutes", name: "会议纪要", digest: "d3", source: "enterprise", kind: "minutes", mandatory: true,
};
const disabled: TrialSkill = {
  ...personal, skill_id: "personal-report", name: "试用整理包", state: "disabled", digest: "d4",
};
const catalog = [active, mandatory, personal, disabled];
const personalTab = () => fireEvent.click(screen.getByTestId("tab-personal"));

beforeEach(() => {
  call.mockReset().mockResolvedValue(catalog);
});

it("同名技能按来源分组，搜索只过滤本机清单，清空可恢复全部", async () => {
  render(<SkillsView />);
  expect((await screen.findByTestId("skill-builtin-weekly")).textContent).toContain("内置");
  expect(screen.queryByTestId("skill-personal-work")).toBeNull();
  const search = screen.getByTestId("skill-search");
  fireEvent.change(search, { target: { value: "项目周报" } });
  expect(screen.queryByTestId("skill-s-minutes")).toBeNull();
  personalTab();
  expect((await screen.findByTestId("skill-personal-work")).textContent).toContain("个人");
  expect(screen.queryByTestId("skill-builtin-weekly")).toBeNull();
  expect(screen.queryByTestId("skill-personal-report")).toBeNull();
  fireEvent.change(search, { target: { value: "" } });
  expect(await screen.findByTestId("skill-personal-report")).toBeTruthy();
  expect(call.mock.calls.every(([cmd]) => cmd === "list_trial_skills")).toBe(true);
});

it("企业强制技能不可停用，并说明原因", async () => {
  render(<SkillsView />);
  const button = await screen.findByTestId("toggle-s-minutes") as HTMLButtonElement;
  expect(button.disabled).toBe(true);
  expect(button.title).toContain("企业强制技能");
  expect((screen.getByTestId("toggle-builtin-weekly") as HTMLButtonElement).disabled).toBe(false);
});

it("显式选用生效版本，固定与停用绑定 ID 和当前摘要", async () => {
  const use = vi.fn();
  const change = vi.fn();
  render(<SkillsView onUse={use} onChange={change} />);
  fireEvent.click(await screen.findByTestId("use-builtin-weekly"));
  expect(use).toHaveBeenCalledWith("builtin-weekly");
  fireEvent.click(screen.getByTestId("pin-builtin-weekly"));
  await waitFor(() => expect(call).toHaveBeenCalledWith("pin_trial_skill", { skillId: "builtin-weekly", pinned: true }));
  await waitFor(() => expect(change).toHaveBeenCalledWith(catalog));
  fireEvent.click(screen.getByTestId("toggle-builtin-weekly"));
  await waitFor(() => expect(call).toHaveBeenCalledWith("disable_trial_skill", { skillId: "builtin-weekly", digest: "d1" }));
});

it("停用版本重新启用时须向宿主申请新回执", async () => {
  render(<SkillsView />);
  personalTab();
  fireEvent.click(await screen.findByTestId("toggle-personal-report"));
  await waitFor(() => expect(call).toHaveBeenCalledWith("activate_trial_skill", { skillId: "personal-report", digest: "d4", rollback: false }));
});

it("安装完成才能申请生效，待生效版本不可重复申请或选用", async () => {
  const pending = { ...personal, state: "pending_activation" };
  call.mockResolvedValue([personal]);
  render(<SkillsView onUse={vi.fn()} />);
  personalTab();
  await screen.findByTestId("skill-personal-work");
  expect(screen.queryByTestId("use-personal-work")).toBeNull();
  call.mockResolvedValue([pending]);
  fireEvent.click(screen.getByTestId("activate-personal-work"));
  await waitFor(() => expect(screen.getByTestId("state-personal-work").textContent).toBe("待生效"));
  expect(call).toHaveBeenCalledWith("activate_trial_skill", { skillId: personal.skill_id, digest: personal.digest, rollback: false });
  expect(screen.queryByTestId("activate-personal-work")).toBeNull();
  expect(screen.queryByTestId("use-personal-work")).toBeNull();
});

it("旧分组的迟到响应不能覆盖我的技能", async () => {
  let resolveFirst!: (rows: TrialSkill[]) => void;
  call.mockImplementationOnce(() => new Promise((resolve) => { resolveFirst = resolve; }));
  render(<SkillsView />);
  personalTab();
  await screen.findByTestId("skill-personal-work");
  resolveFirst([active]);
  await Promise.resolve();
  expect(screen.getByTestId("skill-personal-work")).toBeTruthy();
});

it("只传文件名和内容，预检时展示资源与许可，确认后按摘要安装", async () => {
  call.mockImplementation(async (cmd) => {
    if (cmd === "inspect_trial_skill") return { item: personal, current_version: null, duplicate: false };
    if (cmd === "install_trial_skill") return [personal];
    return [];
  });
  render(<SkillsView />);
  const upload = screen.getByTestId("skill-file");
  fireEvent.change(upload, { target: { files: [new File(["hello"], "SKILL.md")] } });
  const review = await screen.findByTestId("skill-review");
  expect(review.textContent).toContain("内部自用");
  expect(review.textContent).toContain("SKILL.md");
  expect(call).toHaveBeenCalledWith("inspect_trial_skill", { filename: "SKILL.md", payload: "aGVsbG8=" });
  expect(call.mock.calls.some(([cmd]) => cmd === "install_trial_skill")).toBe(false);
  fireEvent.click(within(review).getByRole("button", { name: "确认安装" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("install_trial_skill", { filename: "SKILL.md", payload: "aGVsbG8=", digest: "d2" }));
  expect(await screen.findByTestId("activate-personal-work")).toBeTruthy();
});

it("升级和回退确认显示原版本与目标版本，取消后不写入", async () => {
  const current = { ...personal, state: "active", version: "2.0.0", digest: "d5" };
  const old = { ...personal, state: "standby" };
  call.mockResolvedValue([current, old]);
  render(<SkillsView />);
  personalTab();
  fireEvent.click(await screen.findByRole("button", { name: /回退到 1\.0\.0/ }));
  const review = await screen.findByTestId("skill-review");
  expect(review.textContent).toContain("2.0.0");
  fireEvent.click(within(review).getByRole("button", { name: "取消" }));
  expect(call.mock.calls.some(([cmd]) => cmd === "activate_trial_skill")).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: /回退到 1\.0\.0/ }));
  fireEvent.click(screen.getByRole("button", { name: "确认回退" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("activate_trial_skill", { skillId: old.skill_id, digest: "d2", rollback: true }));
});

it("预检失败保留具体原因，文件选择可重试", async () => {
  call.mockImplementation(async (cmd) => {
    if (cmd === "inspect_trial_skill") throw new Error("禁止脚本");
    return catalog;
  });
  render(<SkillsView />);
  fireEvent.change(screen.getByTestId("skill-file"), { target: { files: [new File(["data"], "bad.zip")] } });
  expect((await screen.findByRole("alert")).textContent).toContain("禁止脚本");
  expect(screen.queryByTestId("skill-review")).toBeNull();
  expect(call.mock.calls.some(([cmd]) => cmd === "install_trial_skill")).toBe(false);
});

it("本地身份不自动访问企业服务，受管身份可主动同步", async () => {
  const { rerender } = render(<SkillsView />);
  await screen.findByTestId("skill-builtin-weekly");
  expect(screen.queryByRole("button", { name: "同步企业技能" })).toBeNull();
  rerender(<SkillsView managed />);
  fireEvent.click(await screen.findByRole("button", { name: "同步企业技能" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("sync_enterprise_skills"));
});


it("技能盘点逐包检查，依赖缺失与禁止脚本分别显示，不执行安装", async () => {
  call.mockImplementation(async (cmd, args) => {
    if (cmd !== "inspect_trial_skill") return catalog;
    const { filename } = args as { filename: string };
    if (filename === "legacy.zip") throw "缺少依赖 office-x";
    if (filename === "script.zip") throw "禁止脚本";
    return { item: personal, current_version: null, duplicate: false };
  });
  render(<SkillsView />);
  personalTab();
  fireEvent.change(await screen.findByTestId("skill-inventory-files"), { target: {
    files: ["first.zip", "legacy.zip", "script.zip"].map((name) => new File(["payload"], name)),
  } });
  const report = await screen.findByTestId("skill-inventory-results");
  expect(report.textContent).toContain("可安装");
  expect(report.textContent).toContain("需适配");
  expect(report.textContent).toContain("缺少依赖 office-x");
  expect(report.textContent).toContain("禁止脚本");
  expect(call.mock.calls.filter(([cmd]) => cmd === "inspect_trial_skill")).toHaveLength(3);
  expect(call.mock.calls.some(([cmd]) => cmd === "install_trial_skill")).toBe(false);
});
