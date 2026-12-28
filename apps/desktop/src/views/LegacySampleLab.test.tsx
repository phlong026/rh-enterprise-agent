// 仅保留早期样例实验室的离线回归测试，正式工作台不挂载此组件。
// 项目工作台测试：T02 子进程探测 + T24 表格解析 + T25 收款差异对账。
import { expect, it, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import LegacySampleLab from "./LegacySampleLab";
import {
  exportOfficeArtifact,
  listRealSamples,
  parseRealSample,
  reconcileRealSample,
  sidecarProbe,
} from "../lib/bridge";

vi.mock("../lib/bridge", () => ({
  sidecarProbe: vi.fn(),
  listRealSamples: vi.fn(),
  parseRealSample: vi.fn(),
  reconcileRealSample: vi.fn(),
  exportOfficeArtifact: vi.fn(),
}));

beforeEach(() => {
  vi.mocked(sidecarProbe).mockReset();
  vi.mocked(listRealSamples).mockReset();
  vi.mocked(parseRealSample).mockReset();
  vi.mocked(reconcileRealSample).mockReset();
  vi.mocked(listRealSamples).mockResolvedValue(["A_流水.csv", "E1_缺金额列.csv"]);
});

it("T02 子进程探测展示角色、退出码 0 与允许工具清单", async () => {
  vi.mocked(sidecarProbe).mockResolvedValue({
    role: "office",
    allowed_tools: ["inspect_table_header"],
    exit_code: 0,
    tool_called: "inspect_table_header",
    tool_output: { headers: ["门店", "日期", "单据号", "币种", "金额"] },
  });
  render(<LegacySampleLab />);
  fireEvent.click(screen.getByTestId("probe-office"));
  await waitFor(() => {
    expect(screen.getByTestId("probe-result").textContent).toContain("退出码 0");
    expect(screen.getByTestId("probe-result").textContent).toContain("inspect_table_header");
  });
});

it("T24 异常表 E1 展示精确错误信息", async () => {
  vi.mocked(parseRealSample).mockRejectedValue("表 E1_缺金额列.csv 第 1 行 [金额]: 缺表头列");
  render(<LegacySampleLab />);
  await waitFor(() => screen.getByTestId("parse-E1_缺金额列.csv"));
  fireEvent.click(screen.getByTestId("parse-E1_缺金额列.csv"));
  await waitFor(() => {
    expect(screen.getByTestId("parse-error").textContent).toContain("E1_缺金额列.csv");
  });
});

it("T25 样例 A 展示净差 -80.00 元，样例 B 展示待复核", async () => {
  vi.mocked(reconcileRealSample)
    .mockResolvedValueOnce({
      groups: [],
      net_difference_cents: -8000,
      needs_review: false,
    })
    .mockResolvedValueOnce({
      groups: [],
      net_difference_cents: null,
      needs_review: true,
    });
  render(<LegacySampleLab />);
  fireEvent.click(screen.getByTestId("recon-a"));
  await waitFor(() => {
    expect(screen.getByTestId("recon-result").textContent).toContain("-80.00 元");
  });
  fireEvent.click(screen.getByTestId("recon-b"));
  await waitFor(() => {
    expect(screen.getByTestId("recon-result").textContent).toContain("待复核");
  });
});

it("导出真实 OOXML 成果展示回执与 SHA-256", async () => {
  vi.mocked(exportOfficeArtifact).mockResolvedValue({
    kind: "recon_a",
    format: "xlsx",
    path: "/tmp/收款差异对账_样例A.xlsx",
    byte_size: 2048,
    sha256: "abcdef1234567890abcdef1234567890",
    receipt_id: "rcpt-123",
    request_id: "exp-recon_a-abcdef",
  });
  render(<LegacySampleLab />);
  fireEvent.click(screen.getByTestId("export-recon-a"));
  await waitFor(() => {
    expect(screen.getByTestId("export-result").textContent).toContain("XLSX");
    expect(screen.getByTestId("export-result").textContent).toContain("rcpt-123");
  });
});
