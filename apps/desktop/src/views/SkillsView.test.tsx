import { beforeEach, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import type { TrialSkill } from "../lib/skillRuntime";
import SkillsView from "./SkillsView";
import weeklyArchive from "../../../../samples/trial-skills/weekly-v2.zip?url&inline";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const active: TrialSkill = {
  skill_id: "builtin-weekly", name: "项目周报", source: "builtin", kind: "weekly",
  version: "1.0.0", digest: "d1", state: "active", mandatory: false, pinned: false,
  files: [], title: "", note: "", description: "整理进度", license: "随应用内置",
  receipt: null, reason: "", activation_id: "a1",
};
const personal: TrialSkill = {
  ...active, skill_id: "personal-work", source: "personal", state: "installed",
  digest: "d2", license: "内部自用", files: [["SKILL.md", 30]], activation_id: "",
};
const mandatory: TrialSkill = {
  ...active, skill_id: "s-minutes", name: "会议纪要", digest: "d3", source: "enterprise", kind: "minutes", mandatory: true,
};
const disabled: TrialSkill = {
  ...personal, skill_id: "personal-report", name: "试用整理包", state: "disabled", digest: "d4",
};
const catalog = [active, mandatory, personal, disabled];
const personalTab = () => fireEvent.click(screen.getByTestId("tab-personal"));

async function chooseFolder() {
  fireEvent.click(await screen.findByRole("button", { name: "从本地导入" }));
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "选择技能文件夹" })); });
}

beforeEach(() => {
  call.mockReset().mockResolvedValue(catalog);
});

it("文件夹只交给技能选择器，显示版本和资源，确认仅传凭据、摘要和工作区", async () => {
  const incoming = { ...personal, version: "2.0.0", digest: "v2", files: [["SKILL.md", 12], ["templates/封面.txt", 30]] };
  call.mockImplementation(async cmd => {
    if (cmd === "inspect_trial_skill_folder") return { item: incoming, ticket: "once", current_version: "1.0.0", duplicate: false };
    if (cmd === "install_trial_skill_folder") return [incoming];
    return [personal];
  });
  render(<SkillsView />);
  await chooseFolder();
  const review = await screen.findByTestId("skill-review");
  expect(review.textContent).toContain("v1.0.0 → v2.0.0");
  expect(review.textContent).toContain("templates/封面.txt");
  expect(review.textContent).toContain("内部自用");
  expect(call).toHaveBeenCalledWith("inspect_trial_skill_folder", { scope: "local" });
  expect(call.mock.calls.map(([cmd]) => cmd)).toEqual(["list_trial_skills", "inspect_trial_skill_folder"]);
  fireEvent.click(within(review).getByRole("button", { name: "确认安装" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("install_trial_skill_folder", { scope: "local", ticket: "once", digest: "v2" }));
  expect(await screen.findByTestId("activate-personal-work")).toBeTruthy();
  expect(call.mock.calls.some(([cmd]) => cmd.includes("business") || cmd.startsWith("activate_"))).toBe(false);
});

it("取消文件夹选择、重复版本、预检失败和取消安装均不自动写入", async () => {
  const decisions = [null, { item: personal, current_version: null, duplicate: true, ticket: null,
      existing: {state:"installed", verification:"verified"} },
    { item: personal, current_version: null, duplicate: false, ticket: "cancel" }];
  call.mockImplementation(async cmd => {
    if (cmd !== "inspect_trial_skill_folder") return [personal];
    if (decisions.length) return decisions.shift();
    throw "技能文件夹缺少 SKILL.md";
  });
  render(<SkillsView />);
  await chooseFolder();
  await waitFor(() => expect((screen.getByText("从本地导入") as HTMLButtonElement).disabled).toBe(false));
  expect(screen.queryByTestId("skill-review")).toBeNull();
  await chooseFolder();
  expect((await screen.findByTestId("skill-review")).textContent).toContain("已安装");
  expect(screen.queryByTestId("confirm-install")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "关闭" }));
  await chooseFolder();
  fireEvent.click(await screen.findByRole("button", { name: "取消" }));
  await chooseFolder();
  expect((await screen.findByRole("alert")).textContent).toContain("缺少 SKILL.md");
  expect(call.mock.calls.every(([cmd]) => ["list_trial_skills", "inspect_trial_skill_folder"].includes(cmd))).toBe(true);
});

it("定位目录只发送个人范围，受管和隔离页不能打开全部历史内容", async () => {
  const page = render(<SkillsView />);
  personalTab();
  fireEvent.click(await screen.findByRole("button", { name: "打开技能目录" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("open_trial_skill_root", { scope: "local" }));
  page.rerender(<SkillsView managed scope="session-a" />);
  personalTab();
  await screen.findByTestId("skill-personal-work");
  expect(screen.queryByText("打开技能目录")).toBeNull();
  page.rerender(<SkillsView managed offline isolated={{ "s-minutes": "d3" }} scope="session-b" />);
  await screen.findByTestId("skill-s-minutes");
  for (const text of ["选择技能文件夹", "打开技能目录", "从本地导入"]) expect(screen.queryByText(text)).toBeNull();
});

it("工作区切换后丢弃迟来的文件夹凭据，不允许用同岗位的其他账号安装", async () => {
  let finish!: (value: unknown) => void;
  call.mockImplementation(async cmd => cmd === "inspect_trial_skill_folder"
    ? new Promise(resolve => { finish = resolve; }) : [personal]);
  const page = render(<SkillsView managed scope="session-a" />);
  await chooseFolder();
  expect(call).toHaveBeenCalledWith("inspect_trial_skill_folder", { scope: "session-a" });
  page.rerender(<SkillsView managed scope="session-b" />);
  await act(async () => finish({ item: personal, current_version: null, duplicate: false, ticket: "old" }));
  expect(screen.queryByTestId("confirm-install")).toBeNull();
  expect(call.mock.calls.some(([cmd]) => cmd.startsWith("install_"))).toBe(false);
});

it("同名技能按来源分组，搜索只过滤本机清单，清空可恢复全部", async () => {
  render(<SkillsView />);
  expect((await screen.findByTestId("skill-builtin-weekly")).textContent).toContain("内置");
  expect(screen.queryByTestId("skill-personal-work")).toBeNull();
  const search = screen.getByTestId("skill-search");
  fireEvent.change(search, { target: { value: "项目周报" } });
  expect(screen.queryByTestId("skill-s-minutes")).toBeNull();
  personalTab();
  expect((await screen.findByTestId("skill-personal-work")).textContent).toContain("个人");
  expect(screen.queryByTestId("skill-builtin-weekly")).toBeNull();
  expect(screen.queryByTestId("skill-personal-report")).toBeNull();
  fireEvent.change(search, { target: { value: "" } });
  expect(await screen.findByTestId("skill-personal-report")).toBeTruthy();
  expect(call.mock.calls.every(([cmd]) => cmd === "list_trial_skills")).toBe(true);
});

it("企业强制技能不可停用，并说明原因", async () => {
  render(<SkillsView />);
  const button = await screen.findByTestId("toggle-s-minutes") as HTMLButtonElement;
  expect(button.disabled).toBe(true);
  expect(button.title).toContain("企业强制技能");
  expect((screen.getByTestId("toggle-builtin-weekly") as HTMLButtonElement).disabled).toBe(false);
});

it("显式选用生效版本，固定与停用绑定 ID 和当前摘要", async () => {
  const use = vi.fn();
  const change = vi.fn();
  render(<SkillsView onUse={use} onChange={change} />);
  fireEvent.click(await screen.findByTestId("use-builtin-weekly"));
  expect(use).toHaveBeenCalledWith(active);
  fireEvent.click(screen.getByTestId("pin-builtin-weekly"));
  await waitFor(() => expect(call).toHaveBeenCalledWith("pin_trial_skill", { skillId: "builtin-weekly", pinned: true }));
  await waitFor(() => expect(change).toHaveBeenCalledWith(catalog));
  fireEvent.click(screen.getByTestId("toggle-builtin-weekly"));
  await waitFor(() => expect(call).toHaveBeenCalledWith("disable_trial_skill", { skillId: "builtin-weekly", digest: "d1" }));
});

it("停用版本重新启用时须向宿主申请新回执", async () => {
  render(<SkillsView />);
  personalTab();
  fireEvent.click(await screen.findByTestId("toggle-personal-report"));
  await waitFor(() => expect(call).toHaveBeenCalledWith("activate_trial_skill", { skillId: "personal-report", digest: "d4", rollback: false }));
});

it("安装完成才能申请生效，待生效版本不可重复申请或选用", async () => {
  const pending = { ...personal, state: "pending_activation" };
  call.mockResolvedValue([personal]);
  render(<SkillsView onUse={vi.fn()} />);
  personalTab();
  await screen.findByTestId("skill-personal-work");
  expect(screen.queryByTestId("use-personal-work")).toBeNull();
  call.mockResolvedValue([pending]);
  fireEvent.click(screen.getByTestId("activate-personal-work"));
  await waitFor(() => expect(screen.getByTestId("state-personal-work").textContent).toBe("待生效"));
  expect(call).toHaveBeenCalledWith("activate_trial_skill", { skillId: personal.skill_id, digest: personal.digest, rollback: false });
  expect(screen.queryByTestId("activate-personal-work")).toBeNull();
  expect(screen.queryByTestId("use-personal-work")).toBeNull();
});

it("旧分组的迟到响应不能覆盖我的技能", async () => {
  let resolveFirst!: (rows: TrialSkill[]) => void;
  call.mockImplementationOnce(() => new Promise((resolve) => { resolveFirst = resolve; }));
  render(<SkillsView />);
  personalTab();
  await screen.findByTestId("skill-personal-work");
  resolveFirst([active]);
  await Promise.resolve();
  expect(screen.getByTestId("skill-personal-work")).toBeTruthy();
});

it("只传文件名和内容，预检时展示资源与许可，确认后按摘要安装", async () => {
  call.mockImplementation(async (cmd) => {
    if (cmd === "inspect_trial_skill") return { item: personal, current_version: null, duplicate: false };
    if (cmd === "install_trial_skill") return [personal];
    return [];
  });
  render(<SkillsView />);
  const upload = screen.getByTestId("skill-file");
  fireEvent.change(upload, { target: { files: [new File(["hello"], "SKILL.md")] } });
  const review = await screen.findByTestId("skill-review");
  expect(review.textContent).toContain("内部自用");
  expect(review.textContent).toContain("SKILL.md");
  expect(call).toHaveBeenCalledWith("inspect_trial_skill", { filename: "SKILL.md", payload: "aGVsbG8=" });
  expect(call.mock.calls.some(([cmd]) => cmd === "install_trial_skill")).toBe(false);
  fireEvent.click(within(review).getByRole("button", { name: "确认安装" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("install_trial_skill", { filename: "SKILL.md", payload: "aGVsbG8=", digest: "d2" }));
  expect(await screen.findByTestId("activate-personal-work")).toBeTruthy();
});

it("升级和回退确认显示原版本与目标版本，取消后不写入", async () => {
  const current = { ...personal, state: "active", version: "2.0.0", digest: "d5" };
  const old = { ...personal, state: "standby" };
  call.mockResolvedValue([current, old]);
  render(<SkillsView />);
  personalTab();
  fireEvent.click(await screen.findByRole("button", { name: /回退到 1\.0\.0/ }));
  const review = await screen.findByTestId("skill-review");
  expect(review.textContent).toContain("2.0.0");
  fireEvent.click(within(review).getByRole("button", { name: "取消" }));
  expect(call.mock.calls.some(([cmd]) => cmd === "activate_trial_skill")).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: /回退到 1\.0\.0/ }));
  fireEvent.click(screen.getByRole("button", { name: "确认回退" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("activate_trial_skill", { skillId: old.skill_id, digest: "d2", rollback: true }));
});

it("预检失败保留具体原因，文件选择可重试", async () => {
  call.mockImplementation(async (cmd) => {
    if (cmd === "inspect_trial_skill") throw new Error("禁止脚本");
    return catalog;
  });
  render(<SkillsView />);
  fireEvent.change(screen.getByTestId("skill-file"), { target: { files: [new File(["data"], "bad.zip")] } });
  expect((await screen.findByRole("alert")).textContent).toContain("禁止脚本");
  expect(screen.queryByTestId("skill-review")).toBeNull();
  expect(call.mock.calls.some(([cmd]) => cmd === "install_trial_skill")).toBe(false);
});

it("本地身份不自动访问企业服务，受管身份可主动同步", async () => {
  const { rerender } = render(<SkillsView />);
  await screen.findByTestId("skill-builtin-weekly");
  expect(screen.queryByRole("button", { name: "同步企业技能" })).toBeNull();
  rerender(<SkillsView managed />);
  fireEvent.click(await screen.findByRole("button", { name: "同步企业技能" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("sync_enterprise_skills"));
});


it("技能盘点逐包检查，依赖缺失与禁止脚本分别显示，不执行安装", async () => {
  call.mockImplementation(async (cmd, args) => {
    if (cmd !== "inspect_trial_skill") return catalog;
    const { filename } = args as { filename: string };
    if (filename === "legacy.zip") throw "缺少依赖 office-x";
    if (filename === "script.zip") throw "禁止脚本";
    return { item: personal, current_version: null, duplicate: false };
  });
  render(<SkillsView />);
  personalTab();
  fireEvent.change(await screen.findByTestId("skill-inventory-files"), { target: {
    files: ["first.zip", "legacy.zip", "script.zip"].map((name) => new File(["payload"], name)),
  } });
  const report = await screen.findByTestId("skill-inventory-results");
  expect(report.textContent).toContain("可安装");
  expect(report.textContent).toContain("需适配");
  expect(report.textContent).toContain("缺少依赖 office-x");
  expect(report.textContent).toContain("禁止脚本");
  expect(call.mock.calls.filter(([cmd]) => cmd === "inspect_trial_skill")).toHaveLength(3);
  expect(call.mock.calls.some(([cmd]) => cmd === "install_trial_skill")).toBe(false);
});

it.each([
  ["active","verified","已生效","回执已核对"],
  ["installed","verified","待启用","申请生效"],
  ["disabled","verified","已停用","手动启用"],
  ["standby","verified","历史版本","回退"],
  ["quarantined","verified","已隔离","重新核验"],
  ["quarantined","copy_invalid","已隔离","副本异常"],
  ["active","copy_invalid","副本异常","恢复备份"],
  ["active","receipt_invalid","回执异常","重新申请生效"],
  ["installed","unconfirmed","生效未确认","刷新目录"],
  ["active","scan_unavailable","扫描不可用","重新核验"],
])("T12 重复导入 %s / %s 展示宿主核对结果和人工处理路径，不重复写入",async(state,verification,label,hint)=>{
  const entry={...personal,state,activation_id:state==="active"?"receipt-id":""};
  const existing={state,verification,activation_id:entry.activation_id};
  call.mockImplementation(async cmd=>cmd==="inspect_trial_skill_folder"
    ? {item:personal,existing,current_version:"1.0.0",duplicate:true,ticket:null}:[entry]);
  render(<SkillsView onUse={vi.fn()} />);
  personalTab();
  await screen.findByTestId("skill-personal-work");
  await chooseFolder();
  const review=await screen.findByTestId("skill-review");
  expect(review.textContent).toContain(label);
  expect(review.textContent).toContain(hint);
  expect(review.textContent).not.toContain("v1.0.0 → v1.0.0");
  expect(review.querySelectorAll("button")).toHaveLength(1);
  if(state==="active"&&verification!=="verified")expect(screen.queryByTestId("use-personal-work")).toBeNull();
  fireEvent.click(within(review).getByRole("button",{name:"关闭"}));
  expect(call.mock.calls.every(([cmd])=>["list_trial_skills","inspect_trial_skill_folder"].includes(cmd))).toBe(true);
});

it("T16 盘点按各个已存副本分别展示缺件、停用、隔离、待启用、历史和生效状态，旧宿主只标待核对",async()=>{
  const checks=[
    ["active","copy_invalid","副本异常"],["disabled","verified","已停用"],
    ["quarantined","verified","已隔离"],["installed","verified","待启用"],
    ["standby","verified","历史版本"],["active","verified","已生效"],
    ["active","receipt_invalid","回执异常"],["installed","","待核对"],
  ];
  call.mockImplementation(async(cmd,args)=>{
    if(cmd!=="inspect_trial_skill")return catalog;
    const number=Number((args as {filename:string}).filename.split(".")[0]);
    const [state,verification]=checks[number];
    return {item:{...personal,digest:"d"+number},current_version:null,duplicate:true,
      existing:verification?{state,verification,activation_id:state==="active"?"receipt-id":""}:undefined};
  });
  render(<SkillsView />);
  personalTab();
  const files=checks.map((_,index)=>new File(["payload"],index+".zip"));
  fireEvent.change(await screen.findByTestId("skill-inventory-files"),{target:{files}});
  const results=within(await screen.findByTestId("skill-inventory-results")).getAllByRole("listitem");
  expect(results).toHaveLength(checks.length);
  for(const [index,item] of results.entries())expect(item.textContent).toContain(checks[index][2]);
  expect(results[0].textContent).toContain("恢复备份");
  expect(results[2].textContent).toContain("重新核验");
  expect(results[7].textContent).not.toContain("已安装");
  expect(call.mock.calls.every(([cmd])=>["list_trial_skills","inspect_trial_skill"].includes(cmd))).toBe(true);
});

it("T16 盘点途中切换工作区时停止余下包的复核，不能把上一人的状态带到新目录",async()=>{
  let finish!:(value:unknown)=>void;
  const paused=new Promise<unknown>(resolve=>{finish=resolve;});
  const inspections=vi.fn(()=>paused);
  call.mockImplementation(async cmd=>cmd==="inspect_trial_skill"?inspections():catalog);
  const page=render(<SkillsView managed scope="first" />);
  personalTab();
  const reads=vi.spyOn(FileReader.prototype,"readAsDataURL");
  const files=["first.zip","second.zip"].map(name=>new File(["payload"],name));
  fireEvent.change(await screen.findByTestId("skill-inventory-files"),{target:{files}});
  await waitFor(()=>expect(inspections).toHaveBeenCalledTimes(1));
  page.rerender(<SkillsView managed scope="next" />);
  personalTab();
  await act(async()=>{
    finish({item:personal,duplicate:true,existing:{state:"active",verification:"receipt_invalid"}});
    await paused;
  });
  const count=reads.mock.calls.length;
  reads.mockRestore();
  expect(count).toBe(1);
  expect(inspections).toHaveBeenCalledTimes(1);
  expect(screen.queryByTestId("skill-inventory-results")).toBeNull();
  expect(screen.getByTestId("state-personal-work").textContent).toContain("已安装");
});

it("预检逐步列出受控动作和具体阈值，不把说明标作任意程序", async () => {
  const weekly = { ...personal, workflow: [
    { tool: "require_columns", source: 1, columns: ["分项", "权重", "本期完成率"] },
    { tool: "require_photos", count: 2 },
    { tool: "check_progress", lag_pp: 3 },
    { tool: "set_slide", page: 5, title: "现场复核", note: "核实偏差" },
    { tool: "add_checklist", text: "现场人员核实照片" },
  ] };
  call.mockImplementation(async (cmd) => cmd === "inspect_trial_skill"
    ? { item: weekly, current_version: null, duplicate: false } : catalog);
  render(<SkillsView />);
  fireEvent.change(screen.getByTestId("skill-file"), { target: { files: [new File(["sample"], "SKILL.md")] } });
  const review = await screen.findByTestId("skill-review");
  const lines = within(review).getAllByTestId("workflow-step").map((item) => item.textContent);
  expect(lines).toHaveLength(5);
  expect(lines[0]).toContain("分项、权重、本期完成率");
  expect(lines[1]).toContain("2 张");
  expect(lines[2]).toContain("落后计划达到或超过 3 个百分点");
  expect(lines[3]).toContain("第 5 页");
  expect(lines[3]).toContain("核实偏差");
  expect(lines[3]).toContain("保留手动编辑");
  expect(lines[4]).toContain("现场人员核实照片");
  expect(review.textContent).toContain("不会发送给模型");
  expect(review.textContent).toContain("另存前需逐项确认");
  expect(call.mock.calls.some(([cmd]) => cmd === "install_trial_skill")).toBe(false);
});

it("已安装版本详情展示对账阈值和责任人核查，含历史步骤差异", async () => {
  const owner = { ...mandatory, workflow: [{ tool: "check_owners" }] };
  const recon = { ...active, name: "对账审核", skill_id: "s-recon", kind: "recon",
    workflow: [{ tool: "check_variance", limit_cents: 1234 }] };
  const newer = { ...recon, version: "2.0.0", digest: "new", state: "installed",
    workflow: [{ tool: "check_variance", limit_cents: 100 }] };
  call.mockResolvedValue([owner, recon, newer]);
  render(<SkillsView />);
  const ownerPanel = await screen.findByTestId("skill-s-minutes");
  expect(ownerPanel.textContent).toContain("责任人");
  expect(screen.getByTestId("skill-s-recon").textContent).toContain("12.34 元");
  fireEvent.click(screen.getByRole("button", { name: /升级到 2.0.0/ }));
  const review = await screen.findByTestId("skill-review");
  expect(review.textContent).toContain("原版本");
  expect(review.textContent).toContain("净差绝对值达到或超过 12.34 元");
  expect(review.textContent).toContain("重复单据待复核时跳过");
  expect(review.textContent).toContain("1.00 元");
});

it("我的技能按需展开五个随包样例，仅在手动确认、申请生效后才能选用", async () => {
  const upload = { filename: "SKILL.md", payload: "QUJD" };
  call.mockImplementation(async (cmd) => {
    if (cmd === "sample_skill_package") return upload;
    if (cmd === "inspect_trial_skill") return { item: personal, current_version: null, duplicate: false };
    if (cmd === "install_trial_skill") return [personal];
    if (cmd === "activate_trial_skill") return [{ ...personal, state: "active" }];
    return [];
  });
  const onUse = vi.fn();
  render(<SkillsView onUse={onUse} />);
  expect(screen.queryByTestId("bundled-skills")).toBeNull();
  personalTab();
  const toggle = await screen.findByTestId("bundled-skills");
  expect(toggle.getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByTestId("sample-skill-weekly")).toBeNull();
  fireEvent.click(toggle);
  expect(toggle.getAttribute("aria-expanded")).toBe("true");
  for (const kind of ["weekly", "recon", "minutes", "weekly-v2", "needs-adaptation"]) {
    expect(screen.getByTestId("sample-skill-" + kind)).toBeTruthy();
  }
  expect(call.mock.calls.every(([cmd]) => cmd === "list_trial_skills")).toBe(true);
  fireEvent.click(screen.getByTestId("sample-skill-weekly"));
  const review = await screen.findByTestId("skill-review");
  expect(call).toHaveBeenCalledWith("sample_skill_package", { kind: "weekly" });
  expect(call).toHaveBeenCalledWith("inspect_trial_skill", upload);
  expect(call.mock.calls.some(([cmd]) => cmd === "install_trial_skill")).toBe(false);
  fireEvent.click(within(review).getByTestId("confirm-install"));
  const activate = await screen.findByTestId("activate-personal-work");
  expect(call).toHaveBeenCalledWith("install_trial_skill", { ...upload, digest: "d2" });
  expect(call.mock.calls.some(([cmd]) => cmd === "activate_trial_skill")).toBe(false);
  expect(screen.queryByTestId("use-personal-work")).toBeNull();
  fireEvent.click(activate);
  const use = await screen.findByTestId("use-personal-work");
  expect(call).toHaveBeenCalledWith("activate_trial_skill", { skillId: personal.skill_id, digest: "d2", rollback: false });
  expect(onUse).not.toHaveBeenCalled();
  fireEvent.click(use);
  expect(onUse).toHaveBeenCalledWith(expect.objectContaining({skill_id:"personal-work",state:"active"}));
});

it("升级 ZIP 要先比对版本，取消、重复及缺少依赖均不写入", async () => {
  const newest = { ...personal, version: "2.0.0", digest: "v2" };
  const zipped = { filename: "weekly-v2.zip", payload: "UEsDBA==" };
  call.mockImplementation(async (cmd, args) => {
    if (cmd === "sample_skill_package") {
      const { kind } = args as { kind: string };
      if (kind === "weekly-v2") return zipped;
      return { filename: kind === "needs-adaptation" ? "needs-adaptation.zip" : "SKILL.md", payload: "YWJj" };
    }
    if (cmd === "inspect_trial_skill") {
      const { filename } = args as { filename: string };
      if (filename === "needs-adaptation.zip") throw "缺少依赖 example-unavailable-host，不自动下载";
      return { item: filename === "SKILL.md" ? personal : newest,
        current_version: "1.0.0", duplicate: filename === "SKILL.md" };
    }
    return [{ ...personal, state: "active" }];
  });
  render(<SkillsView />);
  personalTab();
  await screen.findByTestId("skill-personal-work");
  const pick = (kind: string) => {
    const toggle = screen.getByTestId("bundled-skills");
    if (toggle.getAttribute("aria-expanded") === "false") fireEvent.click(toggle);
    fireEvent.click(screen.getByTestId("sample-skill-" + kind));
  };
  pick("weekly-v2");
  const update = await screen.findByTestId("skill-review");
  expect(call).toHaveBeenCalledWith("inspect_trial_skill", zipped);
  expect(update.textContent).toContain("v1.0.0 → v2.0.0");
  fireEvent.click(within(update).getByRole("button", { name: "取消" }));
  pick("weekly");
  expect((await screen.findByTestId("skill-review")).textContent).toContain("未重复写入");
  expect(screen.queryByTestId("confirm-install")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "关闭" }));
  pick("needs-adaptation");
  expect((await screen.findByRole("alert")).textContent).toContain("example-unavailable-host");
  expect(screen.queryByTestId("skill-review")).toBeNull();
  expect(call.mock.calls.some(([cmd]) => ["install_trial_skill", "activate_trial_skill"].includes(cmd))).toBe(false);
});

it("切到受管工作区后不保留本机试用入口或迟到的样例内容", async () => {
  let finish!: (file: { filename: string; payload: string }) => void;
  call.mockImplementation((cmd) => cmd === "sample_skill_package"
    ? new Promise((resolve) => { finish = resolve; }) : Promise.resolve([]));
  const { rerender } = render(<SkillsView />);
  personalTab();
  fireEvent.click(await screen.findByTestId("bundled-skills"));
  fireEvent.click(screen.getByTestId("sample-skill-minutes"));
  expect(call).toHaveBeenCalledWith("sample_skill_package", { kind: "minutes" });
  rerender(<SkillsView managed />);
  await act(async () => { finish({ filename: "SKILL.md", payload: "YWJj" }); });
  expect(screen.queryByTestId("bundled-skills")).toBeNull();
  personalTab();
  await screen.findByText(/还没有个人技能。可从本地导入/);
  expect(screen.queryByTestId("bundled-skills")).toBeNull();
  expect(screen.queryByTestId("skill-review")).toBeNull();
  expect(call.mock.calls.some(([cmd]) => cmd === "inspect_trial_skill")).toBe(false);
});

it("文件选择按原始字节传递 ZIP，不受 WebView 提供的 MIME 参数干扰", async () => {
  const payload = weeklyArchive.slice(weeklyArchive.indexOf(",") + 1);
  const bytes = Uint8Array.from(atob(payload), (char) => char.charCodeAt(0));
  expect(Array.from(bytes.slice(0, 4))).toEqual([80, 75, 3, 4]);
  call.mockImplementation(async (cmd) => cmd === "inspect_trial_skill"
    ? { item: personal, current_version: null, duplicate: false } : []);
  render(<SkillsView />);
  const picker = screen.getByTestId("skill-file");
  for (const type of ["application/x-zip-compressed", "", 'application/zip;name="a,b"']) {
    const file = new File([bytes], "项目资料.ZIP", { type });
    fireEvent.change(picker, { target: { files: [file] } });
    const review = await screen.findByTestId("skill-review");
    const calls = call.mock.calls.filter(([cmd]) => cmd === "inspect_trial_skill");
    expect(calls[calls.length - 1][1]).toEqual({ filename: file.name, payload });
    fireEvent.click(within(review).getByRole("button", { name: "取消" }));
  }
});

it("安装前逐项显示用户声明的资源许可与项目限制", async()=>{
  const master="templates/周报.master.txt";
  const item={...personal,master,project:"园区",resource_rights:[
    {path:master,bytes:62,sha256:"sha256:"+"a".repeat(64),owner:"合成项目部",license:"部门内部",scope:"personal-readonly",distribution:"internal-only",evidence:"SAMPLE-RIGHTS-01",derived_from:"基础样本"},
  ]};
  call.mockImplementation(async cmd=>cmd==="inspect_trial_skill"?{item,current_version:null,duplicate:false}:[]);
  render(<SkillsView/>);
  fireEvent.change(screen.getByTestId("skill-file"),{target:{files:[new File(["hello"],"master.zip")]}});
  const block=await screen.findByTestId("skill-review");
  for(const label of ["园区",master,"合成项目部","部门内部","仅限内部","SAMPLE-RIGHTS-01","基础样本","不赋予对外发布权限"]){
    expect(block.textContent).toContain(label);
  }
});

it("按需检查本机扫描器，停机后可以重试，不能把恢复误当成已激活", async () => {
  let healthy = false;
  call.mockImplementation(async cmd => {
    if (cmd === "trial_skill_scan_health") return {ready:healthy,engine:"local-v1",policy_digest:"f".repeat(64),checked_at:1690000000000,reason:healthy?"":"扫描暂停，技能仅可隔离待审"};
    return catalog;
  });
  render(<SkillsView/>);
  await screen.findByTestId("skill-builtin-weekly");
  fireEvent.click(screen.getByRole("button", {name:"检查扫描器"}));
  expect((await screen.findByTestId("scan-status")).textContent).toContain("仅可隔离待审");
  healthy = true;
  fireEvent.click(screen.getByRole("button", {name:"重新检查"}));
  await waitFor(() => expect(screen.getByTestId("scan-status").textContent).toContain("扫描器可用"));
  expect(screen.getByTestId("scan-status").textContent).toContain("local-v1");
  expect(screen.getByTestId("scan-status").textContent).not.toContain("仅可隔离待审");
  expect(call.mock.calls.map(([cmd]) => cmd)).toEqual(["list_trial_skills","trial_skill_scan_health","trial_skill_scan_health"]);
});

it("核验中断时单包和批量盘点都说明待审，不会承诺可安装或自动启用", async () => {
  const pending = {...personal, state:"quarantined", reason:"扫描器未响应，暂不可用"};
  let saved = false;
  call.mockImplementation(async cmd => {
    if (cmd === "inspect_trial_skill") return {item:pending,current_version:null,duplicate:false};
    if (cmd === "install_trial_skill") { saved=true;throw "已保存待审，扫描器恢复后请重新核验"; }
    return saved?[pending]:[];
  });
  render(<SkillsView/>);
  personalTab();
  const files = [new File(["sample"], "sample.zip")];
  fireEvent.change(await screen.findByTestId("skill-inventory-files"), {target:{files}});
  const results = await screen.findByTestId("skill-inventory-results");
  expect(results.textContent).toContain("隔离待审");
  expect(results.textContent).not.toContain("可安装");
  fireEvent.change(screen.getByTestId("skill-file"), {target:{files}});
  const review = await screen.findByTestId("skill-review");
  expect(review.textContent).toContain(pending.reason);
  expect(review.textContent).not.toContain("预检通过");
  fireEvent.click(within(review).getByRole("button", {name:"仅保存待审"}));
  expect((await screen.findByRole("alert")).textContent).toContain("重新核验");
  expect(await screen.findByRole("button", {name:"重新核验"})).toBeTruthy();
  expect(call.mock.calls.some(([cmd]) => cmd==="activate_trial_skill")).toBe(false);
});

it("隔离介质只接受本次获准的企业包摘要，申请生效后不向上层传入个人或旧版本", async () => {
  const onUse = vi.fn(), onChange = vi.fn();
  const old = { ...mandatory, digest: "old", version: "0.9.0" };
  const wrongSource = { ...mandatory, source: "personal" };
  const ready = { ...mandatory, state: "installed" };
  call.mockResolvedValueOnce([...catalog.filter(v => v !== mandatory), old, ready, wrongSource])
    .mockResolvedValueOnce([...catalog, old]);
  render(<SkillsView managed offline isolated={{ "s-minutes": mandatory.digest }} onChange={onChange} onUse={onUse} />);
  const action = await screen.findByTestId("activate-s-minutes");
  expect(screen.queryByText(/0\.9\.0/)).toBeNull();
  expect(screen.queryByTestId("skill-builtin-weekly")).toBeNull();
  for (const entry of ["tab-personal", "skill-file", "skill-inventory-files", "bundled-skills"]) {
    expect(screen.queryByTestId(entry)).toBeNull();
  }
  expect(screen.queryByText("同步企业技能")).toBeNull();
  expect(screen.queryByTestId("use-s-minutes")).toBeNull();
  fireEvent.click(action);
  await waitFor(() => expect(onChange).toHaveBeenCalledWith([mandatory]));
  expect(call).toHaveBeenCalledWith("activate_trial_skill", { skillId: mandatory.skill_id, digest: mandatory.digest, rollback: false });
  expect(onUse).not.toHaveBeenCalled();
  fireEvent.click(await screen.findByTestId("use-s-minutes"));
  expect(onUse).toHaveBeenCalledWith(mandatory);
});

it("隔离会话变化时清空版本确认，上一会话的技能回执不能更新当前技能清单", async () => {
  const onChange = vi.fn();
  let finish!: (result: TrialSkill[]) => void;
  call.mockResolvedValueOnce([{ ...mandatory, state: "installed" }])
    .mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }))
    .mockResolvedValueOnce(catalog);
  const page = render(<SkillsView managed offline isolated={{ "s-minutes": mandatory.digest }} onChange={onChange} />);
  fireEvent.click(await screen.findByTestId("activate-s-minutes"));
  page.rerender(<SkillsView managed offline isolated={{ "s-minutes": "new" }} onChange={onChange} />);
  await act(async () => finish([mandatory]));
  expect(onChange).not.toHaveBeenCalled();
  expect(screen.queryByTestId("skill-s-minutes")).toBeNull();
  expect(await screen.findByText(/没有与介质授权匹配的企业技能/)).toBeTruthy();
});

it("异常的在线隔离标记拒绝展示技能或同步入口", async () => {
  render(<SkillsView managed isolated={{ "s-minutes": mandatory.digest }} />);
  await screen.findByText(/隔离授权状态异常/);
  expect(screen.queryByText("同步企业技能")).toBeNull();
  expect(screen.queryByTestId("skill-file")).toBeNull();
  expect(screen.queryByTestId("skill-s-minutes")).toBeNull();
  expect(call).not.toHaveBeenCalled();
});
