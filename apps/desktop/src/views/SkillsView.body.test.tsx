import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import type { TrialSkill } from "../lib/skillRuntime";
import SkillsView from "./SkillsView";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const builtin: TrialSkill = {
  skill_id: "builtin-weekly", name: "项目周报", source: "builtin", kind: "weekly", state: "active",
  version: "1.0.0", digest: "d1", mandatory: false, pinned: false, files: [], title: "", note: "",
  description: "整理进度", license: "随应用内置", receipt: null, reason: "", activation_id: "a1",
};
const personal: TrialSkill = { ...builtin, skill_id: "personal-test", source: "personal", state: "installed", digest: "d2" };
const company: TrialSkill = { ...builtin, skill_id: "s-weekly", source: "enterprise", digest: "d3" };
const historical: TrialSkill = { ...personal, state: "standby", version: "0.9.0", digest: "d4" };
let catalog: TrialSkill[];
type Response = { format: string; text: string; valid_until: number | null };
const read = vi.fn<(source: string, version: string) => Promise<Response>>();
const text = (value: string): Response => ({ format: "markdown", text: value, valid_until: Date.now() + 60_000 });
const show = async (row: TrialSkill) => {
  const card = await screen.findByTestId("skill-" + row.skill_id);
  fireEvent.click(within(card).getByRole("button", {
    name: (row.source === "builtin" ? "查看内置声明" : "查看正文") + " v" + row.version,
  }));
  return card;
};
beforeEach(() => {
  catalog = [builtin, company, personal];
  read.mockReset().mockImplementation(async (source, version) =>
    source === "builtin" ? { ...text("随程序提供的整理说明"), format: "builtin" } : text(source + " / " + version));
  call.mockReset().mockImplementation(async (cmd, args) => {
    if (cmd === "read_trial_skill_body") {
      const { selection } = args as { selection: TrialSkill };
      return read(selection.source, selection.version);
    }
    if (cmd === "list_trial_skills") return catalog;
    throw Error("只读详情不应触发其他命令");
  });
});
afterEach(() => vi.useRealTimers());

it("同名三来源只按选中的工作区、来源、编号和版本读取，内置声明单独标明", async () => {
  render(<SkillsView managed scope="team-a" />);
  await screen.findByTestId("skill-s-weekly");
  expect(read).not.toHaveBeenCalled();
  const internal = await show(builtin);
  expect(await within(internal).findByText("随程序提供的整理说明")).toBeTruthy();
  expect(internal.textContent).toContain("无独立 SKILL.md");
  const work = await show(company);
  expect(await within(work).findByText("enterprise / 1.0.0")).toBeTruthy();
  expect(work.textContent).not.toContain("随程序提供的整理说明");
  fireEvent.click(screen.getByTestId("tab-personal"));
  const me = await show(personal);
  expect(await within(me).findByText("personal / 1.0.0")).toBeTruthy();
  expect(screen.queryByText("enterprise / 1.0.0")).toBeNull();
  for (const { skill_id, source, version, digest, state } of catalog) {
    expect(call).toHaveBeenCalledWith("read_trial_skill_body", {
      scope: "team-a", selection: { skill_id, source, version, digest, state },
    });
  }
  expect(read).toHaveBeenCalledTimes(3);
});

it("只把原文当纯文本，切换版本不能复用其他摘要，收起后清除正文", async () => {
  catalog = [personal, historical];
  const content = "## 标题\n<button>不会执行</button>\n[查看](资料.md)";
  read.mockResolvedValueOnce(text(content));
  render(<SkillsView />);
  fireEvent.click(screen.getByTestId("tab-personal"));
  const card = await show(personal);
  const body = await within(card).findByText((_v, node) => node?.tagName === "PRE" && node.textContent === content);
  expect(body.querySelector("button,a")).toBeNull();
  fireEvent.click(within(card).getByRole("button", { name: "收起正文 v1.0.0" }));
  expect(body.isConnected).toBe(false);
  await show(historical);
  expect(await within(card).findByText("personal / 0.9.0")).toBeTruthy();
  expect(call).toHaveBeenCalledWith("read_trial_skill_body", {
    scope: "local", selection: { skill_id: "personal-test", source: "personal", version: "0.9.0", digest: "d4", state: "standby" },
  });
});

it("工作区切换或失去焦点后不展示迟到的正文", async () => {
  let finish!: (value: Response) => void;
  read.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  const page = render(<SkillsView managed scope="team-a" />);
  await show(company);
  page.rerender(<SkillsView managed scope="team-b" />);
  await screen.findByTestId("skill-s-weekly");
  await act(async () => finish(text("不应跨账号显示")));
  expect(screen.queryByText("不应跨账号显示")).toBeNull();
  await show(company);
  await screen.findByText("enterprise / 1.0.0");
  fireEvent.blur(window);
  expect(screen.queryByText("enterprise / 1.0.0")).toBeNull();
});

it("授权到期即清除正文，隔离、待生效项不提供阅读按钮", async () => {
  catalog = [company, { ...builtin, state: "quarantined" }, { ...personal, state: "pending_activation" }];
  render(<SkillsView managed scope="team-a" />);
  const card = await screen.findByTestId("skill-s-weekly");
  expect(within(screen.getByTestId("skill-builtin-weekly")).queryByRole("button", { name: /查看内置声明/ })).toBeNull();
  vi.useFakeTimers();
  read.mockResolvedValueOnce({ ...text("即将到期"), valid_until: Date.now() + 1000 });
  await act(async () => { fireEvent.click(within(card).getByRole("button", { name: "查看正文 v1.0.0" })); });
  expect(screen.getByText("即将到期")).toBeTruthy();
  await act(async () => vi.advanceTimersByTimeAsync(1000));
  expect(screen.queryByText("即将到期")).toBeNull();
  await act(async () => { fireEvent.click(screen.getByTestId("tab-personal")); });
  expect(screen.queryByRole("button", { name: /查看正文/ })).toBeNull();
});

it("受管身份缺少有效租期时，正文不会进入页面", async () => {
  read.mockResolvedValueOnce({ ...text("不要展示"), valid_until: null })
    .mockResolvedValueOnce({ ...text("仍不可展示"), valid_until: Date.now() - 1 });
  render(<SkillsView managed scope="team-a" />);
  const card = await show(company);
  expect((await within(card).findByRole("alert")).textContent).toContain("授权已到期");
  expect(card.querySelector("pre")).toBeNull();
  fireEvent.click(within(card).getByRole("button", { name: "重新读取" }));
  expect((await within(card).findByRole("alert")).textContent).toContain("授权已到期");
  expect(card.querySelector("pre")).toBeNull();
});

it("刷新目录时隐藏正文，原版本迟到响应不能替换新版本", async () => {
  let finish!: (value: Response) => void;
  read.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  render(<SkillsView managed scope="team-a" />);
  await show(company);
  const next = { ...company, digest: "next", version: "2.0.0" };
  catalog = [next];
  await act(async () => { fireEvent.click(screen.getByTestId("tab-enterprise")); });
  await show(next);
  await screen.findByText("enterprise / 2.0.0");
  await act(async () => finish(text("已替换的旧版本")));
  expect(screen.queryByText("已替换的旧版本")).toBeNull();
  expect(screen.getByText("enterprise / 2.0.0")).toBeTruthy();
});

it("拒绝读取不泄露先前正文，手动重试重新核验", async () => {
  read.mockRejectedValueOnce("此版本已撤回");
  render(<SkillsView managed scope="team-a" />);
  const card = await show(company);
  expect((await within(card).findByRole("alert")).textContent).toContain("此版本已撤回");
  expect(card.querySelector("pre")).toBeNull();
  fireEvent.click(within(card).getByRole("button", { name: "重新读取" }));
  expect(await within(card).findByText("enterprise / 1.0.0")).toBeTruthy();
  expect(read).toHaveBeenCalledTimes(2);
});
