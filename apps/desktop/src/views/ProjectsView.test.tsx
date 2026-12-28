import { beforeEach, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import ProjectsView from "./ProjectsView";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const props = { scope: "local", onOpen: vi.fn(), onNew: vi.fn() };
const projects = [{ name: "云栖庭院", tasks: 1, updated_at: 1 }, { name: "望山别院", tasks: 0, updated_at: 2 }];
const hit = { id: "job-1", title: "会议纪要待复核", project: "云栖庭院", status: "review", skill_name: "会议纪要", file_names: [], updated_at: 1 };
const results = { hits: [hit], notice: null, next_offset: null };
const library = (project: string) => ({ project, sources: [], hits: [], invalidated: 0,
  access: { library: true, memory: true, formats: ["pptx", "xlsx", "docx"] }, applied_skill:"builtin-minutes", memories: [
  { memory_id: "m", scope: "project", key: "format", value: "docx", effective: true, source: "用户在本机确认", revision: "r1", expires_at: null },
] });

beforeEach(() => {
  vi.clearAllMocks();
  call.mockReset().mockImplementation(async (cmd, args) => {
    const data = args as { project: string };
    if (cmd === "list_trial_projects") return projects;
    if (cmd === "list_project_library") return library(data.project);
    if (cmd === "search_trial_jobs") return data.project === projects[0].name ? results : { ...results, hits: [] };
    throw new Error("非项目入口 " + cmd);
  });
});

it("项目页从真实目录进入原任务，按项目新建并传入偏好", async () => {
  render(<ProjectsView {...props} />);
  await screen.findByText("会议纪要待复核");
  expect(call).toHaveBeenCalledWith("search_trial_jobs", { scope: "local", project: "云栖庭院", query: "", offset: 0 });
  fireEvent.click(screen.getByRole("button", { name: /会议纪要待复核/ }));
  expect(props.onOpen).toHaveBeenCalledWith("job-1");
  fireEvent.click(screen.getByRole("button", { name: "新建任务" }));
  expect(props.onNew).toHaveBeenCalledWith("云栖庭院");
  fireEvent.click(await screen.findByRole("button", { name: "按偏好新建" }));
  await waitFor(() => expect(props.onNew).toHaveBeenCalledWith("云栖庭院", "builtin-minutes", { project: "云栖庭院", revision: "r1" }));
  expect(screen.queryByTestId("probe-office")).toBeNull();
  expect(screen.queryByTestId("export-recon-a")).toBeNull();
});

it("首次无项目时不填充样例，创建后选择刚建立的项目", async () => {
  call.mockImplementation(async (cmd) => {
    if (cmd === "list_trial_projects") return [];
    if (cmd === "create_trial_project") return [projects[1]];
    if (cmd === "list_project_library") return library("望山别院");
    return { ...results, hits: [] };
  });
  render(<ProjectsView {...props} />);
  await screen.findByText(/还没有项目/);
  expect(screen.queryByText("云栖庭院")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "新建项目" }));
  fireEvent.change(screen.getByLabelText("项目名称"), { target: { value: " 望山别院 " } });
  fireEvent.click(screen.getByRole("button", { name: "确认创建" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("create_trial_project", { scope: "local", name: "望山别院" }));
  await screen.findByRole("heading", { name: "望山别院" });
  expect(await screen.findByText(/此项目还没有任务/)).toBeTruthy();
});

it("受管项目只读取当前会话获准的资料库，切换项目时丢弃旧任务", async () => {
  let release!: (v: unknown) => void;
  call.mockImplementation(async (cmd, args) => {
    if (cmd === "list_trial_projects") return projects;
    if (cmd === "list_project_library") return {
      ...library((args as { project:string }).project), access: { library:false, memory:false, formats:[] }, memories: [],
    };
    if (cmd === "search_trial_jobs" && (args as { project: string }).project === "云栖庭院") {
      return new Promise((resolve) => { release = resolve; });
    }
    return { ...results, hits: [] };
  });
  render(<ProjectsView {...props} scope="staff" />);
  fireEvent.click(await screen.findByRole("button", { name: /望山别院/ }));
  await screen.findByRole("heading", { name: "望山别院" });
  release(results);
  await Promise.resolve();
  expect(screen.queryByText("会议纪要待复核")).toBeNull();
  await screen.findByText(/当前岗位未开放项目资料或记忆/);
  const loads = call.mock.calls.filter(([cmd]) => cmd === "list_project_library");
  expect(loads.map(([, args]) => args)).toEqual(projects.map(p => ({ scope:"staff", project:p.name, query:"" })));
  expect(screen.queryByRole("button", { name: "选择文件并索引" })).toBeNull();
});

it("项目名冲突明确显示并保留输入", async () => {
  call.mockImplementation(async (cmd, args) => {
    if (cmd === "list_trial_projects") return projects;
    if (cmd === "create_trial_project") throw "项目已存在";
    if (cmd === "list_project_library") return library((args as { project: string }).project);
    return results;
  });
  render(<ProjectsView {...props} />);
  await screen.findByRole("heading", { name: "云栖庭院" });
  fireEvent.click(screen.getByRole("button", { name: "新建项目" }));
  const input = screen.getByLabelText("项目名称") as HTMLInputElement;
  fireEvent.change(input, { target: { value: "云栖庭院" } });
  fireEvent.click(screen.getByRole("button", { name: "确认创建" }));
  expect((await screen.findByRole("alert")).textContent).toContain("项目已存在");
  expect(input.value).toBe("云栖庭院");
});

it("企业项目按偏好新建时只采用在本会话复核过的企业技能", async () => {
  call.mockImplementation(async (cmd, args) => {
    if (cmd === "list_trial_projects") return projects;
    if (cmd === "list_project_library") {
      const data = args as { project: string; useRevision?: string };
      return { ...library(data.project), access: { library: false, memory: true, formats: ["docx"] },
        applied_skill: data.useRevision === "r1" ? "s-minutes" : null };
    }
    return results;
  });
  render(<ProjectsView {...props} scope="staff" />);
  fireEvent.click(await screen.findByRole("button", { name: "按偏好新建" }));
  await waitFor(() => expect(props.onNew).toHaveBeenCalledWith("云栖庭院", "s-minutes", { project: "云栖庭院", revision: "r1" }));
  expect(call).toHaveBeenCalledWith("list_project_library",
    { scope: "staff", project: "云栖庭院", query: "", useRevision: "r1" });
});
