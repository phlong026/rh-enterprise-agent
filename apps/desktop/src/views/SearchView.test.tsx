import { beforeEach, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import SearchView from "./SearchView";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const props = { scope: "local", onOpen: vi.fn(), onNew: vi.fn() };
const projects = ["云栖庭院", "望山别院", ""].map((name) => ({ name, tasks: 1, updated_at: 1 }));
const hit = { id: "office-1", title: "阶段周报", project: "云栖庭院", file_names: ["工程进度.xlsx"], skill_name: "项目周报", status: "review", updated_at: 20 };
const found = { hits: [hit], notice: null, next_offset: null };
const input = (value: string) => fireEvent.change(screen.getByTestId("search-input"), { target: { value } });
const run = () => fireEvent.click(screen.getByTestId("search-run"));

beforeEach(() => {
  vi.clearAllMocks();
  call.mockReset().mockImplementation(async (cmd) => cmd === "list_trial_projects" ? projects : found);
});

it("项目筛选传当前身份和项目，显示获准附件并按原任务号打开", async () => {
  render(<SearchView {...props} />);
  expect(screen.getByTestId("view-title").textContent).toBe("搜索");
  await screen.findByRole("option", { name: "云栖庭院" });
  input("工程进度");
  fireEvent.change(screen.getByTestId("project-filter"), { target: { value: "云栖庭院" } });
  const row = await screen.findByTestId("search-hit");
  expect(row.textContent).toContain("工程进度.xlsx");
  expect(call).toHaveBeenCalledWith("search_trial_jobs", { scope: "local", query: "工程进度", project: "云栖庭院", offset: 0 });
  fireEvent.click(screen.getByRole("button", { name: /阶段周报/ }));
  expect(props.onOpen).toHaveBeenCalledWith("office-1");
  fireEvent.click(screen.getByRole("button", { name: "新建任务" }));
  expect(props.onNew).toHaveBeenCalledWith("云栖庭院");
});

it("清除条件、结果和项目，迟到响应不恢复", async () => {
  let release!: (value: unknown) => void;
  call.mockImplementation(async (cmd) => cmd === "list_trial_projects" ? projects : new Promise((resolve) => { release = resolve; }));
  render(<SearchView {...props} />);
  await screen.findByRole("option", { name: "云栖庭院" });
  input("进度");
  fireEvent.change(screen.getByTestId("project-filter"), { target: { value: "云栖庭院" } });
  fireEvent.click(screen.getByTestId("search-clear"));
  release(found);
  await Promise.resolve();
  expect((screen.getByTestId("search-input") as HTMLInputElement).value).toBe("");
  expect((screen.getByTestId("project-filter") as HTMLSelectElement).value).toBe("");
  expect(screen.queryByTestId("search-hit")).toBeNull();
});

it("源文件变化时只显示失效提示", async () => {
  call.mockImplementation(async (cmd) => cmd === "list_trial_projects" ? projects : { hits: [], notice: "授权已收回", next_offset: null });
  render(<SearchView {...props} />);
  input("周报"); run();
  expect((await screen.findByTestId("search-notice")).textContent).toContain("授权已收回");
  expect(screen.queryByTestId("search-hit")).toBeNull();
});

it("翻页保留已见任务，同一任务只出现一次", async () => {
  call.mockImplementation(async (cmd, args) => {
    if (cmd === "list_trial_projects") return projects;
    if ((args as { offset: number }).offset === 0) return { ...found, next_offset: 12 };
    return { ...found, hits: [hit, { ...hit, id: "task-2", title: "第二份周报" }] };
  });
  render(<SearchView {...props} />);
  input("周报"); run();
  fireEvent.click(await screen.findByRole("button", { name: "加载更多" }));
  await screen.findByText("第二份周报");
  expect(screen.getAllByTestId("search-hit")).toHaveLength(2);
  expect(call).toHaveBeenCalledWith("search_trial_jobs", { scope: "local", query: "周报", project: null, offset: 12 });
  fireEvent.click(screen.getByTestId("search-clear"));
  expect(screen.queryByTestId("search-hit")).toBeNull();
});

it("切换身份不保留旧关键词、任务或筛选项", async () => {
  const { rerender } = render(<SearchView {...props} />);
  input("周报"); run();
  await screen.findByTestId("search-hit");
  rerender(<SearchView {...props} scope="managed-a" />);
  expect(screen.queryByTestId("search-hit")).toBeNull();
  expect((screen.getByTestId("search-input") as HTMLInputElement).value).toBe("");
  await waitFor(() => expect(call).toHaveBeenCalledWith("list_trial_projects", { scope: "managed-a" }));
});
