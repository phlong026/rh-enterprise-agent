import { beforeEach, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import LibraryView from "./LibraryView";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const empty = { project: "甲项目", sources: [], hits: [], memories: [], invalidated: 0 };
const source = { title: "项目进度.md", doc_id: "doc-1", version: "sha256:abc", bytes: 150 };
const indexed = { ...empty, sources: [source] };
const result = { ...indexed, hits: [{ ...source, citation: "doc-1#L3", snippet: "五月底竣工" }] };
const format = {
  scope: "project", key: "format", value: "pptx", memory_id: "mem-1", effective: true,
  revision: "revision-1", expires_at: null, source: "用户在本机确认",
};
const prefs = { ...empty, memories: [format] };

beforeEach(() => {
  call.mockReset().mockResolvedValue(empty);
});

it("只有主动点击建立索引后才打开系统选择器，查询按项目返回行号，撤销不接收路径", async () => {
  call.mockResolvedValueOnce(empty).mockResolvedValueOnce(indexed).mockResolvedValueOnce(result).mockResolvedValueOnce(empty);
  render(<LibraryView project="甲项目" />);
  await screen.findByText(/尚未索引/);
  expect(call.mock.calls).toEqual([["list_project_library", { project: "甲项目", query: "" }]]);
  fireEvent.click(screen.getByRole("button", { name: "选择文件并索引" }));
  expect(await screen.findByText("项目进度.md")).toBeTruthy();
  expect(call).toHaveBeenCalledWith("index_library_file", { project: "甲项目" });
  fireEvent.change(screen.getByLabelText("资料关键词"), { target: { value: "竣工" } });
  fireEvent.click(screen.getByRole("button", { name: "检索" }));
  expect(await screen.findByText("五月底竣工")).toBeTruthy();
  expect(screen.getByText(/第 3 行/)).toBeTruthy();
  expect(call).toHaveBeenCalledWith("list_project_library", { project: "甲项目", query: "竣工" });
  fireEvent.click(screen.getByRole("button", { name: "撤销索引 项目进度.md" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("remove_library_source", {
    project: "甲项目", docId: "doc-1", version: "sha256:abc",
  }));
  expect(await screen.findByText(/尚未索引/)).toBeTruthy();
  expect(screen.queryByText("五月底竣工")).toBeNull();
});

it("项目切换时立即移除旧引用，迟到响应无法覆盖新项目", async () => {
  let release!: (value: unknown) => void;
  call.mockImplementationOnce(() => new Promise((resolve) => { release = resolve; }))
    .mockResolvedValueOnce({ ...empty, project: "乙项目" });
  const { rerender } = render(<LibraryView project="甲项目" />);
  rerender(<LibraryView project="乙项目" />);
  await screen.findByText(/尚未索引/);
  release(result);
  await Promise.resolve();
  expect(screen.queryByText("五月底竣工")).toBeNull();
  expect(screen.queryByText("项目进度.md")).toBeNull();
});

it("原件变化后提示移除失效索引，拒绝读取后旧结果不再显示", async () => {
  call.mockResolvedValueOnce(indexed).mockResolvedValueOnce({ ...empty, invalidated: 1 }).mockRejectedValueOnce("受管身份未启用");
  render(<LibraryView project="甲项目" />);
  await screen.findByText("项目进度.md");
  fireEvent.click(screen.getByRole("button", { name: "刷新资料" }));
  expect(await screen.findByText(/已移除 1 份/)).toBeTruthy();
  expect(screen.queryByText("项目进度.md")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "刷新资料" }));
  expect((await screen.findByRole("alert")).textContent).toContain("受管身份未启用");
  expect(screen.queryByText("项目进度.md")).toBeNull();
});

it("仅显式保存偏好，修改须确认当前版本，删除用原版本标识", async () => {
  call.mockResolvedValueOnce(empty).mockResolvedValueOnce(prefs).mockResolvedValueOnce(prefs).mockResolvedValueOnce(empty);
  render(<LibraryView project="甲项目" />);
  await screen.findByText(/尚未索引/);
  fireEvent.change(screen.getByLabelText("默认格式"), { target: { value: "pptx" } });
  expect(call.mock.calls).toHaveLength(1);
  fireEvent.click(screen.getByRole("button", { name: "保存记忆" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("save_project_memory", {
    project: "甲项目", input: { scope: "project", key: "format", value: "pptx", days: 30, expected: null },
  }));
  await screen.findByText("用户在本机确认");
  fireEvent.change(screen.getByLabelText("默认格式"), { target: { value: "xlsx" } });
  fireEvent.click(screen.getByRole("button", { name: "保存记忆" }));
  expect(call.mock.calls.filter(([cmd]) => cmd === "save_project_memory")).toHaveLength(1);
  fireEvent.click(screen.getByRole("button", { name: "确认覆盖" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("save_project_memory", {
    project: "甲项目", input: { scope: "project", key: "format", value: "xlsx", days: 30, expected: "revision-1" },
  }));
  fireEvent.click(screen.getByRole("button", { name: "删除记忆" }));
  fireEvent.click(screen.getByRole("button", { name: "确认删除" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("remove_project_memory", {
    project: "甲项目", memoryId: "mem-1", revision: "revision-1",
  }));
});

it("用偏好新建前复核有效性，过期和已删除的偏好不再执行", async () => {
  const onUse = vi.fn();
  call.mockResolvedValueOnce(prefs).mockResolvedValueOnce(prefs).mockResolvedValueOnce(empty);
  render(<LibraryView project="甲项目" onUse={onUse} />);
  fireEvent.click(await screen.findByRole("button", { name: "按偏好新建" }));
  await waitFor(() => expect(onUse).toHaveBeenCalledWith("builtin-weekly"));
  fireEvent.click(screen.getByRole("button", { name: "按偏好新建" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "按偏好新建" })).toBeNull());
  expect(onUse).toHaveBeenCalledTimes(1);
});

it("企业规则只读且不可删除", async () => {
  call.mockResolvedValue({ ...empty, memories: [{ ...format, scope: "enterprise" }] });
  render(<LibraryView project="甲项目" />);
  await screen.findByText("企业规则");
  expect(screen.queryByRole("button", { name: "删除记忆" })).toBeNull();
});


it("个人备注只在显式保存后写入，保存后清空输入且不会自动加入新任务", async () => {
  const note = { ...format, scope: "personal", key: "note", value: "请核对签收日期" };
  call.mockResolvedValueOnce(empty).mockResolvedValueOnce({ ...empty, memories: [note] });
  render(<LibraryView project="甲项目" onUse={vi.fn()} />);
  await screen.findByText(/尚未索引/);
  fireEvent.change(screen.getByLabelText("范围"), { target: { value: "personal" } });
  fireEvent.change(screen.getByLabelText("记忆类型"), { target: { value: "note" } });
  const input = screen.getByLabelText("备注内容") as HTMLInputElement;
  fireEvent.change(input, { target: { value: "请核对签收日期" } });
  fireEvent.change(screen.getByLabelText("有效期"), { target: { value: "7" } });
  fireEvent.click(screen.getByRole("button", { name: "保存记忆" }));
  await screen.findByText("请核对签收日期");
  expect(call).toHaveBeenCalledWith("save_project_memory", {
    project: "甲项目", input: { scope: "personal", key: "note", value: "请核对签收日期", days: 7, expected: null },
  });
  expect(input.value).toBe("");
  expect(screen.queryByRole("button", { name: "按偏好新建" })).toBeNull();
});
