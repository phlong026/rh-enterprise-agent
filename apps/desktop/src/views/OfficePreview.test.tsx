import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { expect, it, vi } from "vitest";
import OfficePreview from "./OfficePreview";

const group = {
  store: "东南门", date: "2026-12-28", doc_no: "000039", flow_cents: 500939,
  ledger_cents: 500940, diff_cents: -1, status: "amount_diff", flow_rows: [2], ledger_rows: [3],
};
const workbook = { groups: [group], net_difference_cents: -1, needs_review: false };
const pages = [
  { kind: "cover", title: "南岸项目周报", fields: { 项目: "南岸项目", 周期: "十二月" } },
  { kind: "overall", title: "本周进度", fields: { 本期完成率: "52.54%", 上期完成率: "26%", 计划完成率: "58%", 较上期: "+26.54 个百分点", 较计划: "-5.46 个百分点", 补充说明: "核实材料" } },
  { kind: "breakdown", title: "分项完成率", fields: { 分项1名称: "室内精装", 分项1权重: "83%", 分项1完成率: "59%" } },
  { kind: "photos", title: "现场照片", fields: { 图片数量: "2" }, photos: ["现场照片 1", "现场照片 2"] },
  { kind: "deviation", title: "偏差分析", fields: { 计划偏差: "-5.46 个百分点", 上期对比: "+26.54 个百分点", 偏差说明: "落后计划 5.46 个百分点" } },
  { kind: "next_week", title: "下周计划", fields: { 下周安排: "核对供应清单；确认交付计划" } },
].map((p, i) => ({ photos: [], ...p, index: i + 1 }));
const props = { kind: "weekly", revision: 2, page: 1, preview: { pages }, onPageChange: vi.fn() };

function PagedPreview({ kind, preview }: { kind: string; preview: unknown }) {
  const [page, setPage] = useState(1);
  return <OfficePreview {...props} kind={kind} preview={preview} page={page} onPageChange={setPage} />;
}

it("区分真实零元、单侧缺单与待复核，保留单号和逐笔出处", () => {
  const preview = {
    needs_review: true, net_difference_cents: 12345,
    groups: [
      { ...group, flow_rows: [2, 4], flow_cents: 0, diff_cents: 0, status: "needs_review", reason: "同组多笔" },
      { ...group, doc_no: "000040", status: "ledger_only", flow_rows: [], flow_cents: null, ledger_cents: 0, diff_cents: 0 },
    ],
    review_rows: [{ group_index: 0, side: "流水", row: 4, amount_cents: 1234 }],
  };
  render(<PagedPreview kind="recon" preview={preview} />);
  expect(screen.getByText("结构化预览")).toBeTruthy();
  expect(screen.queryByText(/123\.45/)).toBeNull();
  const table = screen.getByRole("table");
  expect(table.textContent).toContain("000039");
  expect(table.textContent).toContain("同组多笔");
  const second = within(table).getByText("000040").closest("tr")!;
  expect(second.textContent).toContain("0.00");
  expect(second.textContent).toContain("—");
  fireEvent.click(screen.getByRole("button", { name: /^待复核/ }));
  expect(screen.getByRole("table").textContent).toContain("12.34");
  expect(screen.getByRole("table").textContent).toContain("000039");
  fireEvent.click(screen.getByRole("button", { name: "汇总" }));
  expect(screen.getByText(/净差暂不确认/)).toBeTruthy();
});

it("小数金额不丢分、大表分页，换版保留外部选中的页", () => {
  const preview = { ...workbook, groups: Array.from({ length: 30 }, (_, i) => ({ ...group, doc_no: "单据" + (i + 100) })) };
  const change = vi.fn();
  const { rerender } = render(<OfficePreview {...props} kind="recon" page={2} preview={preview} onPageChange={change} />);
  const before = screen.getByRole("table").textContent;
  expect(before).toContain("-0.01");
  expect(before).not.toContain("单据100");
  expect(screen.getByRole("table").querySelectorAll("tbody tr").length).toBeLessThan(30);
  rerender(<OfficePreview {...props} kind="recon" page={2} revision={3} preview={preview} onPageChange={change} />);
  expect(screen.getByRole("table").textContent).toBe(before);
  expect(change).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "上一页" }));
  expect(change).toHaveBeenCalledWith(1);
});

it("仅显示当前周报页，键盘与按钮共用六页边界", () => {
  render(<PagedPreview kind="weekly" preview={{ pages }} />);
  const region = screen.getByRole("region", { name: "结构化预览" });
  expect(screen.getByText("南岸项目周报")).toBeTruthy();
  expect((screen.getByRole("button", { name: "上一页" }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.keyDown(region, { key: "ArrowRight" });
  expect(region.textContent).toContain("52.54%");
  expect(region.textContent).toContain("核实材料");
  expect(screen.queryByText("室内精装")).toBeNull();
  fireEvent.keyDown(region, { key: "PageDown" });
  expect(screen.getByText("室内精装")).toBeTruthy();
  expect(screen.queryByText("核实材料")).toBeNull();
  fireEvent.keyDown(region, { key: "End" });
  expect(region.textContent).toContain("核对供应清单");
  expect((screen.getByRole("button", { name: "下一页" }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.keyDown(region, { key: "ArrowLeft" });
  expect(screen.getByText("落后计划 5.46 个百分点")).toBeTruthy();
  fireEvent.keyDown(region, { key: "Home" });
  expect(screen.getByText("南岸项目周报")).toBeTruthy();
});

it("第 4 页只接受已给的本地图像字节，换版时不回填旧图", () => {
  const png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB";
  const { rerender } = render(<OfficePreview {...props} page={4} photos={[png, "https://example.org/p.jpg"]} />);
  expect(screen.getAllByRole("img")).toHaveLength(1);
  expect(screen.getByRole("img").getAttribute("src")).toBe(png);
  expect(screen.getByText(/照片 2 暂无法预览/)).toBeTruthy();
  fireEvent.error(screen.getByRole("img"));
  expect(screen.queryByRole("img")).toBeNull();
  rerender(<OfficePreview {...props} revision={3} page={4} photos={["file:///private/image.png", "data:image/svg+xml;base64,AAAA"]} />);
  expect(screen.queryByRole("img")).toBeNull();
  expect(document.body.innerHTML).not.toContain("file://");
  expect(document.body.innerHTML).not.toContain("https://example");
});

it("纪要展示标题、决议、行动、日期、待补与逐项出处，原文不得解释为 HTML", () => {
  const preview = {
    title: "南岸工程例会", decisions: ["采用 B 区方案"],
    actions: [{ index: 1, text: "复核清单", owner: "小吴", due: "2026-12-30", source_quote: "清单由小吴负责" },
      { index: 2, text: "验货", owner: "待补", due: "待补", source_quote: "<img src='https://example.org'>" }],
  };
  render(<OfficePreview {...props} kind="minutes" preview={preview} />);
  for (const word of ["南岸工程例会", "采用 B 区方案", "复核清单", "小吴", "2026-12-30", "待补", "清单由小吴负责", "<img src="]) {
    expect(document.body.textContent).toContain(word);
  }
  expect(document.querySelector("img")).toBeNull();
});

it("无权限、结构错误或不支持的格式不解析外部文件", () => {
  const { rerender } = render(<OfficePreview {...props} kind="external" preview={{ url: "https://example.org", path: "/Users/hidden" }} />);
  expect(screen.getByText(/无法安全预览/)).toBeTruthy();
  expect(document.body.textContent).not.toContain("hidden");
  for (const [kind, preview] of [["weekly", { pages: [null] }], ["minutes", { actions: [{ text: {} }] }], ["recon", { groups: [false] }]] as const) {
    rerender(<OfficePreview {...props} kind={kind} preview={preview} />);
    expect(screen.getByText(/无法安全预览/)).toBeTruthy();
    expect(document.querySelector("iframe,object,img,a")).toBeNull();
  }
});

it("大表输入页码可直达末页，按回车跳转且越界时不丢失当前页", () => {
  const groups = Array.from({ length: 61 }, (_, i) => ({ ...group, doc_no: "流水" + (i + 1001) }));
  render(<PagedPreview kind="recon" preview={{ ...workbook, groups }} />);
  const input = screen.getByRole("spinbutton", { name: "跳转页码" });
  fireEvent.change(input, { target: { value: "6" } });
  fireEvent.keyDown(input, { key: "Enter" });
  expect(screen.getByRole("table").textContent).toContain("流水1061");
  expect(screen.getByRole("table").querySelectorAll("tbody tr")).toHaveLength(1);
  const again = screen.getByRole("spinbutton", { name: "跳转页码" });
  fireEvent.change(again, { target: { value: "900" } });
  fireEvent.keyDown(again, { key: "Enter" });
  expect((again as HTMLInputElement).value).toBe("6");
  expect(screen.getByRole("table").textContent).toContain("流水1061");
});

it("汇总页展示两表的行数、日期范围、币种与原始合计，缺失时不臆造", () => {
  const source = { row_count: 2, date_min: "2026-12-10", date_max: "2026-12-28", currency: "CNY", total_cents: 500939, stores: ["南岸","东南门"] };
  const preview = { ...workbook, flow: source, ledger: { ...source, total_cents: 500940, row_count: 1 } };
  const { rerender } = render(<OfficePreview {...props} kind="recon" page={2} preview={preview} />);
  const details = screen.getByRole("region", { name: "两表口径" });
  for (const field of ["2 行", "2026-12-10", "2026-12-28", "CNY", "5,009.39", "5,009.40"]) expect(details.textContent).toContain(field);
  rerender(<OfficePreview {...props} kind="recon" page={2} preview={workbook} />);
  expect(screen.queryByRole("region", { name: "两表口径" })).toBeNull();
});

it("纪要跨决议与行动分页不重复不漏项，换版后超出范围主动纠正页码", () => {
  const decisions = Array.from({ length: 7 }, (_, i) => "决议 " + (i + 1));
  const actions = Array.from({ length: 6 }, (_, i) => ({ index: i + 1, text: "跟进 " + (i + 1), owner: "待补", due: "待补", source_quote: "来自会议记录" }));
  const preview = { title: "会议纪要", actions, decisions };
  const change = vi.fn();
  const { rerender } = render(<OfficePreview {...props} kind="minutes" page={2} onPageChange={change} preview={preview} />);
  expect(screen.getByText("决议 7")).toBeTruthy();
  expect(document.body.textContent).toContain("跟进 5");
  expect(document.body.textContent).not.toContain("跟进 6");
  rerender(<OfficePreview {...props} kind="minutes" page={3} onPageChange={change} preview={preview} />);
  expect(document.body.textContent).toContain("跟进 6");
  expect(document.body.textContent).not.toContain("跟进 5");
  rerender(<OfficePreview {...props} kind="minutes" revision={3} page={3} onPageChange={change} preview={{ ...preview, decisions: [] }} />);
  expect(change).toHaveBeenCalledWith(1);
  expect(document.body.textContent).toContain("跟进 1");
});

it("宿主传来的照片不是字符串时仅显示无法预览", () => {
  render(<OfficePreview {...props} page={4} photos={[{} as string, 42 as unknown as string]} />);
  expect(screen.queryByRole("img")).toBeNull();
  expect(screen.getAllByText(/暂无法预览/)).toHaveLength(2);
});

const localPhotos = ["data:image/png;base64,iVBORw0KGgoAAAAA", "data:image/jpeg;base64,/9j/AAAA"];

it("T27 仅在结构可渲染且没有待复核金额时就绪，同版翻页和回调换引用不重复通知", () => {
  const changed = vi.fn();
  const frame = (preview: unknown, page = 1) => <OfficePreview {...props} kind="recon" page={page}
    preview={preview} onReadyChange={ready => changed(ready)} />;
  const { rerender } = render(frame({ groups: [null] }));
  expect(changed.mock.calls).toEqual([[false]]);
  rerender(frame({ ...workbook, needs_review: true }));
  expect(changed.mock.calls).toEqual([[false]]);
  rerender(frame(workbook));
  rerender(frame({ ...workbook }, 2));
  expect(changed.mock.calls).toEqual([[false], [true]]);
  rerender(frame({}));
  expect(changed).toHaveBeenLastCalledWith(false);
  rerender(<OfficePreview {...props} kind="minutes" onReadyChange={changed}
    preview={{ title: "例会", decisions: ["排定工期"], actions: [] }} />);
  expect(changed).toHaveBeenLastCalledWith(true);
  rerender(<OfficePreview {...props} kind="minutes" onReadyChange={changed}
    preview={{ title: "例会", decisions: [], actions: [] }} />);
  expect(changed).toHaveBeenLastCalledWith(false);
});

it("T27b 即使停留在封面，也等待两张本机照片实际解码。翻页后图片出错会撤销就绪", async () => {
  const changed = vi.fn();
  const { container, rerender } = render(<OfficePreview {...props} onReadyChange={changed} />);
  expect(changed.mock.calls).toEqual([[false]]);
  rerender(<OfficePreview {...props} photos={localPhotos} onReadyChange={changed} />);
  expect(screen.queryByRole("img")).toBeNull();
  const images = container.querySelectorAll("img");
  expect(images).toHaveLength(2);
  let release!: () => void;
  images[1].decode = vi.fn(() => new Promise<void>(resolve => { release = resolve; }));
  fireEvent.load(images[0]);
  fireEvent.load(images[1]);
  expect(images[1].decode).toHaveBeenCalledOnce();
  expect(changed.mock.calls).toEqual([[false]]);
  await act(async () => release());
  expect(changed.mock.calls).toEqual([[false], [true]]);
  rerender(<OfficePreview {...props} page={4} photos={[...localPhotos]} onReadyChange={changed} />);
  const visible = screen.getAllByRole("img");
  expect(container.querySelectorAll("img")).toHaveLength(2);
  expect(changed.mock.calls).toHaveLength(2);
  fireEvent.error(visible[1]);
  expect(changed.mock.calls).toEqual([[false], [true], [false]]);
  expect(screen.getByText(/照片 2 暂无法预览/)).toBeTruthy();
});

it("T27b 图片解码失败时保留错误信息，后续翻页不会恢复就绪", async () => {
  const changed = vi.fn();
  const { container, rerender } = render(<OfficePreview {...props} photos={localPhotos} onReadyChange={changed} />);
  const images = container.querySelectorAll("img");
  expect(images).toHaveLength(2);
  images[0].decode = vi.fn(async () => { throw Error("损坏的合成相片"); });
  await act(async () => { fireEvent.load(images[0]); fireEvent.load(images[1]); });
  expect(screen.getByRole("status").textContent).toContain("无法预览");
  rerender(<OfficePreview {...props} photos={localPhotos} page={4} onReadyChange={changed} />);
  expect(screen.getByText(/照片 1 暂无法预览/)).toBeTruthy();
  expect(changed.mock.calls).toEqual([[false]]);
});

it("T27b 不允许缺图、外链和照片数量不符的周报就绪", () => {
  const changed = vi.fn();
  const { container, rerender } = render(<OfficePreview {...props} photos={localPhotos.slice(0,1)} onReadyChange={changed} />);
  for (const img of container.querySelectorAll("img")) fireEvent.load(img);
  rerender(<OfficePreview {...props} photos={[localPhotos[0], "https://example.org/f.jpg"]} onReadyChange={changed} />);
  expect(container.querySelector('img[src^="https:"]')).toBeNull();
  const missing = { pages: pages.map(p => p.kind !== "photos" ? p : { ...p, photos: ["现场照片 1"] }) };
  rerender(<OfficePreview {...props} preview={missing} photos={localPhotos} onReadyChange={changed} />);
  for (const img of container.querySelectorAll("img")) fireEvent.load(img);
  expect(changed.mock.calls).toEqual([[false]]);
});

it("T27b 换版后不接受旧照片的迟到解码或失败，不能复用同名图片的就绪结果", async () => {
  const changed = vi.fn();
  const { container, rerender } = render(<OfficePreview {...props} photos={localPhotos} onReadyChange={changed} />);
  const old = container.querySelectorAll("img");
  expect(old).toHaveLength(2);
  let finish!: () => void;
  old[1].decode = vi.fn(() => new Promise<void>(resolve => { finish = resolve; }));
  fireEvent.load(old[0]);
  fireEvent.load(old[1]);
  rerender(<OfficePreview {...props} revision={3} photos={localPhotos} onReadyChange={changed} />);
  const now = container.querySelectorAll("img");
  expect(now[0]).not.toBe(old[0]);
  fireEvent.load(now[0]);
  await act(async () => finish());
  expect(changed).not.toHaveBeenCalledWith(true);
  fireEvent.load(now[1]);
  fireEvent.error(old[0]);
  expect(changed).toHaveBeenLastCalledWith(true);
  rerender(<OfficePreview {...props} revision={4} photos={localPhotos} onReadyChange={changed} />);
  expect(changed).toHaveBeenLastCalledWith(false);
});

it("T27b 同版重新读取时，上一组字节的解码失败不影响新图", async () => {
  const changed = vi.fn();
  const { container, rerender } = render(<OfficePreview {...props} photos={localPhotos} onReadyChange={changed} />);
  const image = container.querySelector("img")!;
  let reject!: () => void;
  image.decode = vi.fn(() => new Promise<void>((_, fail) => { reject = () => fail(Error("旧图")); }));
  fireEvent.load(image);
  rerender(<OfficePreview {...props} photos={[localPhotos[0] + "AAAA", localPhotos[1]]} onReadyChange={changed} />);
  const next = container.querySelectorAll("img");
  next[0].decode = vi.fn(async () => {});
  await act(async () => { fireEvent.load(next[0]); fireEvent.load(next[1]); });
  expect(changed.mock.calls).toEqual([[false], [true]]);
  await act(async () => reject());
  expect(changed.mock.calls).toEqual([[false], [true]]);
  rerender(<OfficePreview {...props} photos={[]} onReadyChange={changed} />);
  expect(changed.mock.calls).toEqual([[false], [true], [false]]);
});

it("T27b 照片加载已报错时，迟到的解码成功不能重新开放另存", async () => {
  const changed = vi.fn();
  const { container } = render(<OfficePreview {...props} photos={localPhotos} onReadyChange={changed} />);
  const images = container.querySelectorAll("img");
  let release!: () => void;
  images[0].decode = vi.fn(() => new Promise<void>(resolve => { release = resolve; }));
  fireEvent.load(images[0]);
  fireEvent.load(images[1]);
  fireEvent.error(images[0]);
  await act(async () => release());
  expect(screen.getByRole("status").textContent).toContain("无法预览");
  expect(changed.mock.calls).toEqual([[false]]);
});

it("T27a 只有明确无需复核的对账表可以另存，空值不能替代省略的空数组",()=>{
  const ready=vi.fn();
  const frame=(preview:unknown)=><OfficePreview {...props} kind="recon" preview={preview} onReadyChange={ready}/>;
  const {rerender}=render(frame({...workbook,needs_review:undefined}));
  expect(ready).toHaveBeenLastCalledWith(false);
  rerender(frame({...workbook,review_rows:null}));
  expect(ready).toHaveBeenLastCalledWith(false);
  rerender(frame(workbook));
  expect(ready).toHaveBeenLastCalledWith(true);
});
