// T05 工作台交互测试（AC05A、AC05B 与宿主桥约束）。
import { describe, expect, it, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import App from "./App";
import { advanceTask, fetchUsageSettings, fetchWorkspace, finalizePreview, listProjects, listSamples, previewPage, replaceSampleFile, searchSkills, searchLocal, submitTask, todayBoard } from "./lib/bridge";

vi.mock("./lib/bridge", () => ({
  fetchWorkspace: vi.fn(),
  listSamples: vi.fn(),
  submitTask: vi.fn(),
  listProjects: vi.fn(),
  searchLocal: vi.fn(),
  todayBoard: vi.fn(),
  advanceTask: vi.fn(),
  searchSkills: vi.fn(),
  setSkillEnabled: vi.fn(),
  requestSkillActivation: vi.fn(),
  previewPage: vi.fn(),
  finalizePreview: vi.fn(),
  replaceSampleFile: vi.fn(),
  fetchUsageSettings: vi.fn(),
  switchIdentityMode: vi.fn(),
  setGatewayUrl: vi.fn(),
  signOut: vi.fn(),
  sidecarProbe: vi.fn(),
  listRealSamples: vi.fn().mockResolvedValue([]),
  parseRealSample: vi.fn(),
  reconcileRealSample: vi.fn(),
  exportOfficeArtifact: vi.fn(),
}));

const workspaceFixture = {
  identifier: "com.ronghe.enterprise-agent",
  data_root: "/mock/AppData/com.ronghe.enterprise-agent",
  subdirs: ["db", "skills", "artifacts", "tmp"],
};

const samplesFixture = [
  { id: "sample-progress", name: "工程进度.xlsx", kind: "xlsx", note: "进度表" },
  { id: "sample-photos", name: "现场照片.zip", kind: "zip", note: "照片包" },
];

function setupBridge() {
  vi.mocked(fetchWorkspace).mockResolvedValue(workspaceFixture);
  vi.mocked(listSamples).mockResolvedValue(samplesFixture);
  vi.mocked(submitTask).mockResolvedValue({ task_id: "t-abc", title: "整理项目周报" });
  vi.mocked(listProjects).mockResolvedValue([]);
  vi.mocked(searchLocal).mockResolvedValue({ hits: [], notice: "输入关键词后搜索" });
  vi.mocked(todayBoard).mockResolvedValue({ waiting_confirm: [], running: [], done: [] });
  vi.mocked(advanceTask).mockResolvedValue({ waiting_confirm: [], running: [], done: [] });
  vi.mocked(searchSkills).mockResolvedValue([]);
  vi.mocked(previewPage).mockResolvedValue({
    request_id: "pv-x",
    subject: "local",
    task_id: "t-x",
    artifact_id: "sample-weekly",
    revision: 1,
    page: 1,
    total_pages: 6,
    content: "样例内容 第 1/6 页 · v1",
  });
  vi.mocked(finalizePreview).mockResolvedValue("定稿通过（v1）");
  vi.mocked(replaceSampleFile).mockResolvedValue(2);
  vi.mocked(fetchUsageSettings).mockResolvedValue({
    mode: "standalone",
    model_route: "local-rules",
    gateway_url: null,
    data_dir: "files/standalone",
    scope: "本机技能 + 本机规则（无云端）",
  });
}

function typeDraft(text: string) {
  const input = screen.getByTestId("task-input") as HTMLInputElement;
  fireEvent.change(input, { target: { value: text } });
  return input;
}

beforeEach(() => {
  vi.mocked(submitTask).mockReset();
  vi.mocked(listSamples).mockReset();
  vi.mocked(fetchWorkspace).mockReset();
  vi.mocked(todayBoard).mockReset();
  setupBridge();
});

describe("AC05A 视图切换与状态保留", () => {
  it("切换视图再返回：草稿保留、选中项正确", () => {
    render(<App />);
    typeDraft("用进度表整理周报");
    expect(screen.getByTestId("task-input").getAttribute("value")).toBe("用进度表整理周报");

    // 切到搜索再返回新任务
    fireEvent.click(screen.getByTestId("nav-search"));
    expect(screen.getByTestId("view-title").textContent).toBe("搜索");
    expect(screen.getByTestId("nav-search").getAttribute("aria-current")).toBe("page");

    fireEvent.click(screen.getByTestId("nav-home"));
    expect(screen.getByTestId("task-input").getAttribute("value")).toBe("用进度表整理周报");
    expect(screen.getByTestId("nav-home").getAttribute("aria-current")).toBe("page");
  });

  it("切换视图再返回：滚动位置保留", () => {
    render(<App />);
    const main = screen.getByTestId("main-scroll") as HTMLElement;
    main.scrollTop = 120;

    fireEvent.click(screen.getByTestId("nav-projects"));
    // 离开时记录，进入新视图归零
    expect(main.scrollTop).toBe(0);

    fireEvent.click(screen.getByTestId("nav-home"));
    expect(main.scrollTop).toBe(120);
  });
});

describe("AC05B 提交安全", () => {
  it("中文选词组合中按回车不提交，组合结束后回车提交一次", () => {
    render(<App />);
    const input = typeDraft("核对本月收款");

    // 组合开始：选词过程中的回车不得提交
    fireEvent.compositionStart(input);
    fireEvent.keyDown(input, { key: "Enter" });
    expect(vi.mocked(submitTask)).not.toHaveBeenCalled();

    // 组合结束后的回车：提交
    fireEvent.compositionEnd(input);
    fireEvent.keyDown(input, { key: "Enter" });
    expect(vi.mocked(submitTask)).toHaveBeenCalledTimes(1);
    expect(vi.mocked(submitTask)).toHaveBeenCalledWith("核对本月收款");
  });

  it("双击发送只创建一次任务（单飞防重）", async () => {
    // 挂起的 Promise 模拟后端处理中
    vi.mocked(submitTask).mockReturnValue(new Promise(() => {}));
    render(<App />);
    typeDraft("整理项目周报");

    const send = screen.getByTestId("send-task");
    fireEvent.click(send);
    fireEvent.click(send);
    expect(vi.mocked(submitTask)).toHaveBeenCalledTimes(1);
    expect((send as HTMLButtonElement).disabled).toBe(true);
  });

  it("提交成功展示回执并清空草稿", async () => {
    render(<App />);
    typeDraft("审阅采购合同");
    fireEvent.click(screen.getByTestId("send-task"));

    await waitFor(() => {
      expect(screen.getByTestId("task-receipt").textContent).toContain("t-abc");
    });
    expect(screen.getByTestId("task-input").getAttribute("value")).toBe("");
  });

  it("提交期间编辑草稿不会被异步清空，且看板会重新刷新", async () => {
    let resolveSubmit!: (v: { task_id: string; title: string }) => void;
    vi.mocked(submitTask).mockImplementation(
      () => new Promise((resolve) => { resolveSubmit = resolve; }),
    );
    render(<App />);
    await waitFor(() => expect(vi.mocked(todayBoard)).toHaveBeenCalledTimes(1));

    typeDraft("第一条任务");
    fireEvent.click(screen.getByTestId("send-task"));
    typeDraft("第二条草稿");

    resolveSubmit({ task_id: "t-1", title: "第一条任务" });
    await waitFor(() => {
      expect(screen.getByTestId("task-receipt").textContent).toContain("t-1");
      expect(vi.mocked(todayBoard)).toHaveBeenCalledTimes(2);
    });
    expect(screen.getByTestId("task-input").getAttribute("value")).toBe("第二条草稿");
  });

  it("后端拒绝时错误可见且恢复可提交", async () => {
    vi.mocked(submitTask).mockRejectedValue("任务描述不能为空");
    render(<App />);
    typeDraft("x");
    fireEvent.click(screen.getByTestId("send-task"));

    await waitFor(() => {
      expect(screen.getByTestId("task-error").textContent).toContain("任务描述不能为空");
    });
    expect((screen.getByTestId("send-task") as HTMLButtonElement).disabled).toBe(false);
  });
});

describe("文件选择仅走宿主桥", () => {
  it("点击本机文件调用宿主桥并展示受控样本", async () => {
    render(<App />);
    fireEvent.click(screen.getByTestId("pick-files"));

    await waitFor(() => {
      expect(vi.mocked(listSamples)).toHaveBeenCalledTimes(1);
      expect(screen.getByTestId("file-chip-sample-progress").textContent).toContain("工程进度.xlsx");
    });

    // 移除样本条
    fireEvent.click(screen.getByLabelText("移除 工程进度.xlsx"));
    expect(screen.queryByTestId("file-chip-sample-progress")).toBeNull();
  });
});
