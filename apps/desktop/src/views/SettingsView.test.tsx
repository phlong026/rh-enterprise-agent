// T10 账号与使用设置测试（AC10A 身份切换、AC10B 锁定与拒绝保留旧配置）。
import { expect, it, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import SettingsView from "./SettingsView";
import { fetchUsageSettings, setGatewayUrl, signOut, switchIdentityMode, type UsageSettings } from "../lib/bridge";

vi.mock("../lib/bridge", () => ({
  fetchUsageSettings: vi.fn(),
  switchIdentityMode: vi.fn(),
  setGatewayUrl: vi.fn(),
  signOut: vi.fn(),
}));

const standalone: UsageSettings = {
  mode: "standalone",
  model_route: "local-rules",
  gateway_url: null,
  data_dir: "files/standalone",
  scope: "本机技能 + 本机规则（无云端）",
};

const managed: UsageSettings = {
  mode: "managed",
  model_route: "managed-gateway",
  gateway_url: "https://gateway.ronghe.local",
  data_dir: "files/managed",
  scope: "企业技能 + 获准网关（策略锁定）",
};

beforeEach(() => {
  vi.mocked(fetchUsageSettings).mockReset();
  vi.mocked(switchIdentityMode).mockReset();
  vi.mocked(setGatewayUrl).mockReset();
  vi.mocked(signOut).mockReset();
  vi.mocked(fetchUsageSettings).mockResolvedValue(standalone);
});

it("AC10A 切换受管身份后目录、模型路由与权限随之切换且重启保持由后端持久化", async () => {
  vi.mocked(switchIdentityMode).mockResolvedValue(managed);
  render(<SettingsView />);
  await waitFor(() => screen.getByTestId("mode-badge"));
  expect(screen.getByTestId("mode-badge").textContent).toBe("单机身份");
  expect(screen.getByTestId("data-dir").textContent).toBe("files/standalone");

  fireEvent.click(screen.getByTestId("switch-mode"));
  fireEvent.click(screen.getByTestId("confirm-yes"));

  await waitFor(() => {
    expect(vi.mocked(switchIdentityMode)).toHaveBeenCalledWith("managed");
    expect(screen.getByTestId("mode-badge").textContent).toBe("受管身份");
    expect(screen.getByTestId("data-dir").textContent).toBe("files/managed");
    expect(screen.getByTestId("model-route").textContent).toContain("managed-gateway");
    // 受管模式模型路由带锁定标记（AC10B 敏感项按策略锁定）
    expect(screen.getByTestId("model-route").textContent).toContain("🔒");
  });
});

it("AC10B 未批准网关被拒绝且当前网关保留旧值", async () => {
  vi.mocked(switchIdentityMode).mockResolvedValue(managed);
  vi.mocked(setGatewayUrl).mockRejectedValue("未批准的网关地址，已保留原配置: https://evil.example.com");
  render(<SettingsView />);
  await waitFor(() => screen.getByTestId("gateway-save"));

  fireEvent.click(screen.getByTestId("switch-mode"));
  fireEvent.click(screen.getByTestId("confirm-yes"));
  await waitFor(() => screen.getByTestId("gateway-input"));

  fireEvent.change(screen.getByTestId("gateway-input"), { target: { value: "https://evil.example.com" } });
  fireEvent.click(screen.getByTestId("gateway-save"));

  await waitFor(() => {
    expect(screen.getByTestId("settings-reject").textContent).toContain("未批准");
    // 当前网关显示保留旧配置
    expect(screen.getByTestId("gateway-current").textContent).toBe("https://gateway.ronghe.local");
  });
  expect(vi.mocked(fetchUsageSettings)).toHaveBeenCalledTimes(1);
});

it("AC10B 单机模式网关输入与保存均禁用", async () => {
  render(<SettingsView />);
  await waitFor(() => screen.getByTestId("gateway-input"));
  expect((screen.getByTestId("gateway-input") as HTMLInputElement).disabled).toBe(true);
  expect((screen.getByTestId("gateway-save") as HTMLButtonElement).disabled).toBe(true);
});

it("注销经确认后还原单机默认", async () => {
  vi.mocked(fetchUsageSettings).mockResolvedValue(managed);
  vi.mocked(signOut).mockResolvedValue(standalone);
  render(<SettingsView />);
  await waitFor(() => screen.getByTestId("signout"));

  fireEvent.click(screen.getByTestId("signout"));
  fireEvent.click(screen.getByTestId("confirm-yes"));
  await waitFor(() => {
    expect(vi.mocked(signOut)).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("mode-badge").textContent).toBe("单机身份");
  });
});
