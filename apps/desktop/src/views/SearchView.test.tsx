// T06 搜索视图交互测试（AC06A 过滤、清除选择、失效提示展示）。
import { expect, it, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import SearchView from "./SearchView";
import { listProjects, searchLocal } from "../lib/bridge";

vi.mock("../lib/bridge", () => ({
  listProjects: vi.fn(),
  searchLocal: vi.fn(),
}));

beforeEach(() => {
  vi.mocked(listProjects).mockReset();
  vi.mocked(searchLocal).mockReset();
  vi.mocked(listProjects).mockResolvedValue(["云栖庭院", "望山别院"]);
  vi.mocked(searchLocal).mockResolvedValue({ hits: [], notice: "输入关键词后搜索" });
});

it("加载项目清单并支持按项目过滤搜索（AC06A）", async () => {
  vi.mocked(searchLocal).mockResolvedValue({
    hits: [{ project: "云栖庭院", title: "项目周报", file_name: "工程进度.xlsx" }],
    notice: null,
  });
  render(<SearchView />);

  // 项目清单加载
  await waitFor(() => {
    expect(vi.mocked(listProjects)).toHaveBeenCalledTimes(1);
  });

  // 输入关键词并选择项目
  fireEvent.change(screen.getByTestId("search-input"), { target: { value: "工程进度" } });
  fireEvent.change(screen.getByTestId("project-filter"), { target: { value: "云栖庭院" } });

  await waitFor(() => {
    expect(vi.mocked(searchLocal)).toHaveBeenCalledWith("工程进度", "云栖庭院");
    expect(screen.getAllByTestId("search-hit")[0].textContent).toContain("云栖庭院");
  });
});

it("清除选择清空输入、过滤与结果", async () => {
  vi.mocked(searchLocal).mockResolvedValue({
    hits: [{ project: "望山别院", title: "收款核对", file_name: "" }],
    notice: null,
  });
  render(<SearchView />);
  fireEvent.change(screen.getByTestId("search-input"), { target: { value: "收款" } });
  fireEvent.click(screen.getByTestId("search-run"));

  await waitFor(() => {
    expect(screen.getAllByTestId("search-hit").length).toBe(1);
  });

  fireEvent.click(screen.getByTestId("search-clear"));
  expect((screen.getByTestId("search-input") as HTMLInputElement).value).toBe("");
  expect((screen.getByTestId("project-filter") as HTMLSelectElement).value).toBe("");
  expect(screen.queryByTestId("search-hit")).toBeNull();
});

it("后端失效提示如实展示（AC06B 授权收回场景）", async () => {
  vi.mocked(searchLocal).mockResolvedValue({
    hits: [],
    notice: "项目「云栖庭院」的授权已收回，无可用结果",
  });
  render(<SearchView />);
  fireEvent.change(screen.getByTestId("search-input"), { target: { value: "工程进度" } });
  fireEvent.click(screen.getByTestId("search-run"));

  await waitFor(() => {
    expect(screen.getByTestId("search-notice").textContent).toContain("授权已收回");
  });
  expect(screen.queryByTestId("search-hit")).toBeNull();
});

it("在途搜索被清除选择后，迟到响应不会回填旧结果", async () => {
  let resolveSearch!: (v: { hits: { project: string; title: string; file_name: string }[]; notice: string | null }) => void;
  vi.mocked(searchLocal).mockImplementation(
    () => new Promise((resolve) => { resolveSearch = resolve; }),
  );
  render(<SearchView />);
  fireEvent.change(screen.getByTestId("search-input"), { target: { value: "迟到" } });
  fireEvent.click(screen.getByTestId("search-run"));
  fireEvent.click(screen.getByTestId("search-clear"));

  resolveSearch({
    hits: [{ project: "云栖庭院", title: "过期结果", file_name: "" }],
    notice: null,
  });
  await Promise.resolve();
  expect(screen.queryByTestId("search-hit")).toBeNull();
});
