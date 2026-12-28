import { describe, expect, it, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import App from "./App";

// 测试只关心渲染逻辑，隔离 Tauri IPC
const workspaceFixture = {
  identifier: "com.ronghe.enterprise-agent",
  data_root: "/mock/AppData/com.ronghe.enterprise-agent",
  subdirs: ["db", "skills", "artifacts", "tmp"],
};

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

import { invoke } from "@tauri-apps/api/core";

describe("AC01A 工作台外壳", () => {
  beforeEach(() => {
    vi.mocked(invoke).mockReset();
  });

  it("渲染品牌导航与主入口文案", () => {
    vi.mocked(invoke).mockResolvedValue(workspaceFixture);
    render(<App />);
    expect(screen.getByText("有什么工作，交给我。")).toBeTruthy();
    expect(screen.getByText("荣赫智能")).toBeTruthy();
    // "本地技能"同时出现在导航与占位工具条，断言至少渲染一次
    expect(screen.getAllByText("本地技能").length).toBeGreaterThan(0);
  });

  it("展示本产品独立数据根（AC01 可见证据）", async () => {
    vi.mocked(invoke).mockResolvedValue(workspaceFixture);
    render(<App />);
    await waitFor(() => {
      expect(
        screen.getByText(/com\.ronghe\.enterprise-agent/),
      ).toBeTruthy();
    });
  });

  it("工作区自检失败时给出可见错误而非静默", async () => {
    vi.mocked(invoke).mockRejectedValue("数据根指向旧产品目录，拒绝启动: desktop");
    render(<App />);
    await waitFor(() => {
      expect(screen.getByText(/工作区自检失败/)).toBeTruthy();
    });
  });
});
