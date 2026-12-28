// T09 预览框架测试（AC09A 翻页往返、AC09B 替换失效与定稿阻断）。
import { expect, it, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import PreviewView from "./PreviewView";
import { finalizePreview, previewPage, replaceSampleFile, type RenderedPage } from "../lib/bridge";

vi.mock("../lib/bridge", () => ({
  previewPage: vi.fn(),
  finalizePreview: vi.fn(),
  replaceSampleFile: vi.fn(),
}));

function pagePayload(page: number, revision = 1): RenderedPage {
  return {
    request_id: `pv-${page}-${revision}`,
    subject: "local",
    task_id: "t-weekly",
    artifact_id: "sample-weekly",
    revision,
    page,
    total_pages: 6,
    content: `样例内容 第 ${page}/6 页 · v${revision}`,
  };
}

beforeEach(() => {
  vi.mocked(previewPage).mockReset();
  vi.mocked(finalizePreview).mockReset();
  vi.mocked(replaceSampleFile).mockReset();
  vi.mocked(previewPage).mockImplementation((_, page) =>
    Promise.resolve(pagePayload(page as number)),
  );
});

it("AC09A 翻页往返：页数正确且任务上下文不变", async () => {
  render(<PreviewView taskId="t-weekly" onBack={() => {}} />);
  await waitFor(() => {
    expect(screen.getByTestId("preview-content").textContent).toContain("第 1/6 页");
    expect(screen.getByTestId("page-indicator").textContent).toBe("1 / 6");
  });

  // 前进到第 2 页
  fireEvent.click(screen.getByTestId("page-next"));
  await waitFor(() => {
    expect(screen.getByTestId("preview-content").textContent).toContain("第 2/6 页");
  });
  // 请求始终携带任务号
  expect(vi.mocked(previewPage)).toHaveBeenLastCalledWith("t-weekly", 2);

  // 返回第 1 页
  fireEvent.click(screen.getByTestId("page-prev"));
  await waitFor(() => {
    expect(screen.getByTestId("preview-content").textContent).toContain("第 1/6 页");
  });
  // 任务上下文（header）不变
  expect(screen.getByTestId("revision-badge").textContent).toContain("t-weekly");
});

it("AC09B 文件替换后旧预览清空、定稿阻断", async () => {
  render(<PreviewView taskId="t-weekly" onBack={() => {}} />);
  await waitFor(() => screen.getByTestId("preview-content"));

  vi.mocked(replaceSampleFile).mockResolvedValue(2);
  fireEvent.click(screen.getByTestId("simulate-replace"));

  await waitFor(() => {
    expect(screen.getByTestId("stale-banner").textContent).toContain("失效");
    // 定稿按钮禁用（无当前渲染）
    expect((screen.getByTestId("finalize") as HTMLButtonElement).disabled).toBe(true);
  });
  expect(vi.mocked(finalizePreview)).not.toHaveBeenCalled();
});

it("AC09B 后端拒绝旧版本定稿时错误可见", async () => {
  vi.mocked(finalizePreview).mockRejectedValue("内容已失效（呈现 v1，当前 v2），禁止定稿");
  render(<PreviewView taskId="t-weekly" onBack={() => {}} />);
  await waitFor(() => screen.getByTestId("preview-content"));

  fireEvent.click(screen.getByTestId("finalize"));
  await waitFor(() => {
    expect(screen.getByTestId("preview-error").textContent).toContain("禁止定稿");
  });
});

it("AC09A 定稿成功展示回执", async () => {
  vi.mocked(finalizePreview).mockResolvedValue("定稿通过（v1）");
  render(<PreviewView taskId="t-weekly" onBack={() => {}} />);
  await waitFor(() => screen.getByTestId("preview-content"));

  fireEvent.click(screen.getByTestId("finalize"));
  await waitFor(() => {
    expect(screen.getByTestId("finalize-receipt").textContent).toContain("定稿通过");
  });
});

it("快速连续翻页时丢弃先发后至的旧页响应", async () => {
  const resolvers = new Map<number, (v: RenderedPage) => void>();
  vi.mocked(previewPage).mockImplementation((_, p) => {
    const page = p as number;
    if (page === 1) return Promise.resolve(pagePayload(1));
    return new Promise((resolve) => { resolvers.set(page, resolve); });
  });
  render(<PreviewView taskId="t-weekly" onBack={() => {}} />);
  await waitFor(() => expect(screen.getByTestId("page-indicator").textContent).toBe("1 / 6"));

  fireEvent.click(screen.getByTestId("page-next")); // 请求 2
  fireEvent.click(screen.getByTestId("page-next")); // 请求 3

  // 第 3 页先返回
  resolvers.get(3)!(pagePayload(3));
  await waitFor(() => expect(screen.getByTestId("preview-content").textContent).toContain("第 3/6 页"));

  // 第 2 页迟到，不得覆盖第 3 页
  resolvers.get(2)!(pagePayload(2));
  await Promise.resolve();
  expect(screen.getByTestId("preview-content").textContent).toContain("第 3/6 页");
});
