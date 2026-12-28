// T08 本地技能中心测试（AC08A 分组与同名来源、AC08B 强制锁定）。
import { expect, it, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import SkillsView from "./SkillsView";
import { requestSkillActivation, searchSkills, setSkillEnabled, type SkillRow } from "../lib/bridge";

vi.mock("../lib/bridge", () => ({
  searchSkills: vi.fn(),
  setSkillEnabled: vi.fn(),
  requestSkillActivation: vi.fn(),
}));

const catalog: SkillRow[] = [
  { skill_id: "s-review", name: "合同审阅", source: "enterprise", version: "2026.12", digest: "d1", state: "usable", mandatory: true, activation_request: null },
  { skill_id: "s-weekly", name: "项目周报", source: "builtin", version: "1.0.0", digest: "d2", state: "usable", mandatory: false, activation_request: null },
  { skill_id: "s-weekly-dev", name: "项目周报", source: "personal", version: "0.3.0", digest: "d3", state: "installed", mandatory: false, activation_request: null },
  { skill_id: "s-pack", name: "试用整理包", source: "personal", version: "0.1.0", digest: "d4", state: "disabled", mandatory: false, activation_request: null },
];

beforeEach(() => {
  vi.mocked(searchSkills).mockReset();
  vi.mocked(setSkillEnabled).mockReset();
  vi.mocked(requestSkillActivation).mockReset();
  vi.mocked(searchSkills).mockResolvedValue(catalog);
});

it("AC08A 同名技能两个分组各自可见且来源徽标清晰", async () => {
  render(<SkillsView />);
  // 企业技能分组：内置+企业
  await waitFor(() => {
    expect(vi.mocked(searchSkills)).toHaveBeenCalled();
    expect(screen.queryByTestId("skill-s-weekly")).toBeTruthy();
    expect(screen.queryByTestId("skill-s-weekly-dev")).toBeNull();
  });

  // 切到我的技能分组
  fireEvent.click(screen.getByTestId("tab-personal"));
  await waitFor(() => {
    expect(screen.queryByTestId("skill-s-weekly-dev")).toBeTruthy();
    expect(screen.queryByTestId("skill-s-review")).toBeNull();
  });
  // 同名"项目周报"显示个人来源
  expect(screen.getByTestId("skill-s-weekly-dev").textContent).toContain("个人");
});

it("AC08A 搜索同名技能返回全部来源", async () => {
  vi.mocked(searchSkills).mockResolvedValue(catalog);
  render(<SkillsView />);
  await waitFor(() => screen.getByTestId("skill-list"));

  fireEvent.change(screen.getByTestId("skill-search"), { target: { value: "项目周报" } });
  await waitFor(() => {
    // 企业分组内：内置项目周报可见；个人分组切过去也可见
    expect(screen.getByTestId("skill-s-weekly")).toBeTruthy();
  });
});

it("AC08B 企业强制技能停用按钮禁用并说明原因", async () => {
  render(<SkillsView />);
  await waitFor(() => screen.getByTestId("skill-s-review"));

  const toggle = screen.getByTestId("toggle-s-review") as HTMLButtonElement;
  expect(toggle.disabled).toBe(true);
  expect(toggle.getAttribute("title")).toContain("企业强制技能");
  // 其他技能停用按钮可用
  expect((screen.getByTestId("toggle-s-weekly") as HTMLButtonElement).disabled).toBe(false);
});

it("停用调用宿主桥并用返回结果重绘", async () => {
  const after: SkillRow[] = catalog.map((s) =>
    s.skill_id === "s-pack" ? { ...s, state: "usable" } : s,
  );
  vi.mocked(setSkillEnabled).mockResolvedValue(after.filter((s) => s.source !== "personal"));
  render(<SkillsView />);
  // 切到个人分组操作停用→启用
  fireEvent.click(screen.getByTestId("tab-personal"));
  await waitFor(() => screen.getByTestId("skill-s-pack"));
  fireEvent.click(screen.getByTestId("toggle-s-pack"));

  await waitFor(() => {
    expect(vi.mocked(setSkillEnabled)).toHaveBeenCalledWith("s-pack", true);
  });
});

it("未就绪版本展示待生效且无重复生效入口", async () => {
  const withPending: SkillRow[] = catalog.map((s) =>
    s.skill_id === "s-weekly-dev" ? { ...s, state: "pending_activation", activation_request: "act-x" } : s,
  );
  vi.mocked(searchSkills).mockResolvedValue(withPending);
  render(<SkillsView />);
  fireEvent.click(screen.getByTestId("tab-personal"));
  await waitFor(() => screen.getByTestId("skill-s-weekly-dev"));

  expect(screen.getByTestId("state-s-weekly-dev").textContent).toBe("待生效");
  // 待生效版本不提供"请求生效"按钮（不可重复选择）
  expect(screen.queryByTestId("activate-s-weekly-dev")).toBeNull();
});

it("已安装版本可请求生效", async () => {
  vi.mocked(requestSkillActivation).mockResolvedValue(catalog);
  render(<SkillsView />);
  fireEvent.click(screen.getByTestId("tab-personal"));
  await waitFor(() => screen.getByTestId("skill-s-weekly-dev"));

  fireEvent.click(screen.getByTestId("activate-s-weekly-dev"));
  await waitFor(() => {
    expect(vi.mocked(requestSkillActivation)).toHaveBeenCalledWith("s-weekly-dev");
  });
});

it("切换分组时携带空查询拉取完整目录，清空搜索可恢复全部技能", async () => {
  render(<SkillsView />);
  await waitFor(() => screen.getByTestId("skill-s-review"));

  fireEvent.change(screen.getByTestId("skill-search"), { target: { value: "项目周报" } });
  fireEvent.click(screen.getByTestId("tab-personal"));
  await waitFor(() => {
    expect(vi.mocked(searchSkills)).toHaveBeenLastCalledWith(null, "");
    expect(screen.getByTestId("skill-s-weekly-dev")).toBeTruthy();
  });

  fireEvent.change(screen.getByTestId("skill-search"), { target: { value: "" } });
  await waitFor(() => {
    expect(screen.getByTestId("skill-s-pack")).toBeTruthy();
  });
});

it("切换分组后丢弃旧分组迟到的响应", async () => {
  let resolveFirst!: (rows: SkillRow[]) => void;
  vi.mocked(searchSkills)
    .mockImplementationOnce(() => new Promise((resolve) => { resolveFirst = resolve; }))
    .mockResolvedValueOnce(catalog);
  render(<SkillsView />);

  fireEvent.click(screen.getByTestId("tab-personal"));
  await waitFor(() => expect(screen.getByTestId("skill-s-weekly-dev")).toBeTruthy());

  // 旧请求返回只包含企业技能的数据，不得覆盖当前个人分组
  resolveFirst([catalog[0]]);
  await Promise.resolve();
  expect(screen.getByTestId("skill-s-weekly-dev")).toBeTruthy();
  expect(screen.queryByTestId("skill-s-review")).toBeNull();
});
