import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import SettingsView from "./SettingsView";
import SkillsView from "./SkillsView";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const publicKey = "a5".repeat(32);
const registration = { tenant_id: "trial", subject: "staff", device_id: "desk-1", challenge: "c7".repeat(32) };
const isolated = { "s-minutes": "sha256:" + "b8".repeat(32) };
const identity = { ...registration, scope: "isolated-a", isolated, offline: true, port: 0, role: "工程", expires_at: Date.now() + 120000 };
const props = { identity: null, port: null, onPort: vi.fn(), onIdentity: vi.fn() };
const kit = ' { "edition": "air_gapped", "signature": "PRIVATE_KIT_MARKER" }\n';
const file = (bytes: string | Uint8Array<ArrayBuffer> = kit, name = "kit.json") => new File([bytes], name);
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const fill = (name: string, value: string) => fireEvent.change(screen.getByLabelText(name), { target: { value } });
const select = (item: File) => fireEvent.change(screen.getByLabelText("选择隔离介质"), { target: { files: [item] } });
function register() {
  fill("企业公钥", " " + publicKey + " ");
  fill("企业标识", "trial");
  fill("成员账号", "staff");
  fill("设备编号", "desk-1");
  click("生成登记信息");
}
function prepare() {
  click("导入介质");
  fill("企业公钥", publicKey);
}

beforeEach(() => {
  vi.clearAllMocks();
  call.mockReset().mockImplementation(async cmd => {
    if (cmd === "workspace_info") return { data_root: "合成工作区" };
    if (cmd === "register_isolated_device") return registration;
    if (cmd === "open_isolated_workspace") return identity;
    throw Error("隔离流程调用了其他入口");
  });
});

it("静态页面区分个人登记、隔离授权和普通离线，不显示不适用的模型或导入入口", () => {
  const personal = renderToStaticMarkup(<SettingsView {...props} />);
  expect(personal).toContain("隔离设备");
  expect(personal).toContain("管理员单独提供");
  const managed = renderToStaticMarkup(<SettingsView {...props} identity={identity} />);
  expect(managed).toContain("隔离工作区");
  expect(managed).toContain("核验并执行撤权");
  expect(managed).not.toContain("模型端口");
  expect(managed).not.toContain("生成登记信息");
  const skills = renderToStaticMarkup(<SkillsView managed offline isolated={isolated} />);
  for (const entry of ["我的技能", "同步企业技能", "从本地导入", 'type="file"', "检查扫描器"]) expect(skills).not.toContain(entry);
  expect(skills).toContain("隔离介质");
});

it("每次登记先明确旧介质会失效，取消不写入，确认后只给管理员四项登记信息", async () => {
  render(<SettingsView {...props} />);
  register();
  expect(screen.getByRole("alertdialog").textContent).toContain("旧介质");
  expect(screen.getByRole("alertdialog").textContent).toContain(publicKey);
  expect(call).not.toHaveBeenCalledWith("register_isolated_device", expect.anything());
  click("取消");
  click("生成登记信息");
  click("确认登记设备");
  const output = await screen.findByLabelText("设备登记信息") as HTMLTextAreaElement;
  expect(call).toHaveBeenCalledWith("register_isolated_device", {
    tenantId: "trial", subject: "staff", deviceId: "desk-1", publicKey,
  });
  expect(JSON.parse(output.value)).toEqual(registration);
  expect(output.readOnly).toBe(true);
  expect(output.value).not.toContain(publicKey);
  click("复制登记信息");
  await screen.findByText(/请手动复制/);
  expect(output.selectionEnd - output.selectionStart).toBe(output.value.length);
  click("重新登记设备");
  expect(screen.getByRole("alertdialog").textContent).toContain("旧介质");
  click("取消");
  expect((screen.getByLabelText("设备登记信息") as HTMLTextAreaElement).value).toBe(output.value);
  expect(call.mock.calls.filter(([cmd]) => cmd === "register_isolated_device")).toHaveLength(1);
  fill("设备编号", "desk-2");
  expect(screen.queryByLabelText("设备登记信息")).toBeNull();
  expect(props.onIdentity).not.toHaveBeenCalled();
});

it("公钥和三个编号必填，拒绝以介质自带的文字替代管理员单独交付的公钥", async () => {
  render(<SettingsView {...props} />);
  await screen.findByText("合成工作区");
  fill("企业公钥", "invalid");
  click("生成登记信息");
  expect(screen.getByRole("alert").textContent).toContain("公钥");
  fill("企业公钥", publicKey);
  click("生成登记信息");
  expect(screen.getByRole("alert").textContent).toContain("企业标识");
  click("导入介质");
  fill("企业公钥", "");
  select(file());
  expect(screen.getByRole("alert").textContent).toContain("公钥");
  expect(screen.queryByRole("alertdialog")).toBeNull();
  expect(call.mock.calls.map(([cmd]) => cmd)).toEqual(["workspace_info"]);
});

it("确认前不读文件，取消或更换公钥需要重选，确认后原样提交给本机并切换工作区", async () => {
  render(<SettingsView {...props} />);
  prepare();
  select(file());
  const prompt = screen.getByRole("alertdialog");
  expect(prompt.textContent).toContain("kit.json");
  expect(prompt.textContent).toContain(publicKey);
  expect(prompt.textContent).toContain("签名授权");
  expect(prompt.textContent).toContain("企业技能");
  expect(prompt.textContent).toContain("30 分钟");
  expect(document.body.textContent).not.toContain("PRIVATE_KIT_MARKER");
  click("取消");
  select(file());
  fill("企业公钥", "bc".repeat(32));
  expect(screen.queryByRole("alertdialog")).toBeNull();
  fill("企业公钥", publicKey);
  select(file());
  expect(call).not.toHaveBeenCalledWith("open_isolated_workspace", expect.anything());
  click("确认导入并进入");
  await waitFor(() => expect(props.onIdentity).toHaveBeenCalledWith(identity));
  expect(call.mock.calls.map(([cmd]) => cmd)).toEqual(["workspace_info", "open_isolated_workspace"]);
  expect(call).toHaveBeenCalledWith("open_isolated_workspace", { publicKey, content: kit });
  for (const store of [localStorage, sessionStorage]) {
    expect(JSON.stringify(store)).not.toContain("PRIVATE_KIT_MARKER");
    expect(JSON.stringify(store)).not.toContain(publicKey);
  }
});

it("拒绝空文件、非 JSON、超出 96 KiB 或损坏的 UTF-8，不显示介质原文", async () => {
  render(<SettingsView {...props} />);
  prepare();
  for (const invalid of [file(""), file(kit, "pack.zip"), file("大".repeat(32769))]) {
    select(invalid);
    expect(screen.getByRole("alert").textContent).toContain("96 KiB");
    expect(screen.queryByRole("alertdialog")).toBeNull();
  }
  for (const invalid of [file("PRIVATE_KIT_MARKER"), file(new Uint8Array([123, 255, 125]))]) {
    select(invalid);
    click("确认导入并进入");
    expect((await screen.findByRole("alert")).textContent).toContain("UTF-8");
    expect(document.body.textContent).not.toContain("PRIVATE_KIT_MARKER");
  }
  expect(call.mock.calls.map(([cmd]) => cmd)).toEqual(["workspace_info"]);
});

it("核验失败不保留文件，不切换到非隔离身份，迟到结果不能覆盖另一账号", async () => {
  const page = render(<SettingsView {...props} />);
  prepare();
  call.mockRejectedValueOnce("PRIVATE_KIT_MARKER");
  select(file());
  click("确认导入并进入");
  expect((await screen.findByRole("alert")).textContent).not.toContain("PRIVATE_KIT_MARKER");
  expect(screen.queryByRole("alertdialog")).toBeNull();
  call.mockResolvedValueOnce({ ...identity, offline: false });
  select(file());
  click("确认导入并进入");
  await screen.findByRole("alert");
  expect(props.onIdentity).not.toHaveBeenCalled();
  let finish!: (value: unknown) => void;
  call.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  select(file());
  click("确认导入并进入");
  await waitFor(() => expect(typeof finish).toBe("function"));
  expect((screen.getByRole("button", { name: "连接企业服务" }) as HTMLButtonElement).disabled).toBe(true);
  page.rerender(<SettingsView {...props} identity={{ ...identity, scope: "other" }} />);
  await act(async () => finish(identity));
  expect(props.onIdentity).not.toHaveBeenCalled();
});

it("读取前切换工作区会中止本机读文件，不向宿主提交旧页面选择", async () => {
  const read = vi.spyOn(FileReader.prototype, "readAsArrayBuffer").mockImplementation(() => {});
  const abort = vi.spyOn(FileReader.prototype, "abort");
  try {
    const page = render(<SettingsView {...props} />);
    prepare();
    select(file());
    expect(read).not.toHaveBeenCalled();
    click("确认导入并进入");
    expect(read).toHaveBeenCalledTimes(1);
    page.rerender(<SettingsView {...props} identity={identity} />);
    await screen.findByText("合成工作区");
    expect(abort).toHaveBeenCalledTimes(1);
    expect(call.mock.calls.some(([cmd]) => cmd === "open_isolated_workspace")).toBe(false);
  } finally {
    read.mockRestore();
    abort.mockRestore();
  }
});

it("恰好 96 KiB 的 UTF-8 介质保留所有原始空格，隔离会话可以导入撤权介质", async () => {
  const page = render(<SettingsView {...props} />);
  prepare();
  const raw = kit.padEnd(96 * 1024, " ");
  select(file(raw));
  click("确认导入并进入");
  await waitFor(() => expect(props.onIdentity).toHaveBeenCalledWith(identity));
  expect(call).toHaveBeenCalledWith("open_isolated_workspace", { publicKey, content: raw });
  page.rerender(<SettingsView {...props} identity={identity} />);
  await screen.findByText("合成工作区");
  call.mockResolvedValueOnce(8);
  fill("撤权介质", "synthetic-revocation");
  click("核验并执行撤权");
  await waitFor(() => expect(props.onIdentity).toHaveBeenLastCalledWith(null));
  expect(call).toHaveBeenCalledWith("import_revocation", { scope: identity.scope, media: "synthetic-revocation" });
});

it("已切换账号时旧隔离会话的撤权回执不能退出新账号", async () => {
  const page = render(<SettingsView {...props} identity={identity} />);
  await screen.findByText("合成工作区");
  let finish!: (seq: number) => void;
  call.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  fill("撤权介质", "synthetic-revocation");
  click("核验并执行撤权");
  page.rerender(<SettingsView {...props} identity={{ ...identity, scope: "another", subject: "next" }} />);
  await act(async () => finish(12));
  expect(props.onIdentity).not.toHaveBeenCalled();
  expect(screen.getByText(/next/)).toBeTruthy();
});

it("设备被另一窗口占用时提示退出旧窗口，不引导反复重签", async () => {
  render(<SettingsView {...props} />);
  await screen.findByText("合成工作区");
  prepare();
  select(file());
  call.mockRejectedValueOnce("该设备登记正在使用，请先退出其他试用窗口");
  click("确认导入并进入");
  const message = (await screen.findByRole("alert")).textContent;
  expect(message).toContain("退出其他试用窗口");
  expect(message).not.toContain("重新签发");
  expect(props.onIdentity).not.toHaveBeenCalled();
});
