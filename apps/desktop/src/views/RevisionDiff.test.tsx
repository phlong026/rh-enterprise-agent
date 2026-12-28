import { fireEvent, render, screen, within } from "@testing-library/react";
import { expect, it } from "vitest";
import { blankOptions, type Job } from "../lib/trial";
import RevisionDiff from "./RevisionDiff";

const files = ["进度.csv", "照片1.png", "照片2.png"].map((name, i) =>
  ({ name, size: 30, sha256: String(i + 1).repeat(64) }));
const pages = [
  { kind: "cover", title: "现场周报", fields: { 项目: "合成项目", 周期: "本周" } },
  { kind: "overall", title: "总体进度", fields: { 本期完成率: "52.54%", 上期完成率: "26%", 计划完成率: "58%",
    较上期: "+26.54 个百分点", 较计划: "-5.46 个百分点", 补充说明: "核实材料" } },
  { kind: "breakdown", title: "分项完成率", fields: { 分项1名称: "水电", 分项1权重: "100%", 分项1完成率: "60%" } },
  { kind: "photos", title: "现场照片", fields: { 图片数量: "2" }, photos: ["现场照片 1", "现场照片 2"] },
  { kind: "deviation", title: "偏差分析", fields: { 计划偏差: "-5.46 个百分点", 上期对比: "+26.54 个百分点", 偏差说明: "落后计划 5.46 个百分点" } },
  { kind: "next_week", title: "下周计划", fields: { 下周安排: "合成计划" } },
].map((p, i) => ({ photos: [], ...p, index: i + 1 }));
const weekly = (second: object = {}) => ({ pages: pages.map(p => p.index === 2 ? { ...p, ...second } : p) });

function job(revision: number, preview: unknown = weekly(), kind: "weekly" | "recon" | "minutes" = "weekly"): Job {
  return {
    head: { id: "job-1234567890", title: "合成任务", project: "合成项目", files, skill_name: "示例",
      revision, generation: revision + 1, status: "review", created_at: 1, updated_at: 2 },
    options: { ...blankOptions(), project: "合成项目" }, sha256: String(revision).repeat(64),
    skill: { skill_id: "builtin-" + kind, kind, name: "示例", digest: "sha256:" + "a".repeat(64),
      version: "1.0.0", activation_id: "不展示回执令牌", title: "", note: "" },
    extension: { weekly: "pptx", recon: "xlsx", minutes: "docx" }[kind],
    preview, can_finalize: false, steps: [], receipt: null, inference: null,
    approved_fields: null, warnings: [], error: "",
  };
}

async function show(previous: Job, current: Job) {
  render(<RevisionDiff previous={previous} current={current} />);
  const diff = screen.getByTestId("revision-diff") as HTMLDetailsElement;
  expect(diff.open).toBe(false);
  expect(diff.querySelector("summary")?.textContent).toContain("V1 → V2");
  fireEvent.click(within(diff).getByText("版本差异"));
  await within(diff).findByText("成果摘要");
  return diff;
}
const line = (node: HTMLElement, label: string) =>
  within(node).getByText(label).closest("li")!.textContent!;

it("从已选旧稿到当前稿逐页核对标题和备注，保留小数百分比和百分点", async () => {
  const diff = await show(job(1), job(2, weekly({ title: "进度复核",
    fields: { ...pages[1].fields, 本期完成率: "52.55%", 较计划: "-5.45 个百分点", 补充说明: "优先核实材料" } })));
  const second = line(diff, "第 2 页");
  for (const value of ["总体进度", "进度复核", "备注", "核实材料", "优先核实材料",
    "52.54%", "52.55%", "-5.46 个百分点", "-5.45 个百分点"]) expect(second).toContain(value);
  for (const page of [1, 3, 4, 5, 6]) expect(line(diff, "第 " + page + " 页")).toContain("未变");
  expect(line(diff, "成果摘要")).toContain("变化");
  expect(diff.textContent).not.toContain("不展示回执令牌");
  expect(diff.querySelector("button, a, img")).toBeNull();
});

it("同名照片内容替换会改变第 4 页，文件名、目标路径和图片内容不复制到差异中", async () => {
  const current = job(2);
  current.head.files = [files[0], { ...files[1], sha256: "f".repeat(64) }, files[2]];
  current.receipt = { target: "/Users/演示/不展示/成果.pptx", sha256: current.sha256, request_id: "req",
    revision: 2, receipt_id: "receipt", at: 1, inputs: [], skill_digest: "" };
  const diff = await show(job(1), current);
  expect(line(diff, "输入材料")).toContain("第 2 份");
  expect(line(diff, "第 4 页")).toContain("照片内容");
  expect(diff.textContent).not.toContain("照片1.png");
  expect(diff.textContent).not.toContain("不展示");
});

it("预览失效、缺失、错任务、错项目、相同或倒序版本一律不出现对比入口", () => {
  const old = job(1), current = job(2);
  const others: Job[] = [
    { ...old, unavailable: true }, { ...old, preview: null }, { ...old, sha256: "" },
    { ...old, head: { ...old.head, id: "another" } },
    { ...old, head: { ...old.head, project: "其它项目" } },
    { ...old, options: { ...old.options, project: "其它项目" } },
    { ...old, preview: { pages: [{ ...pages[0], fields: { 项目: "异地", 周期: "本周" } }, ...pages.slice(1)] } },
    job(2), job(3), job(0),
  ];
  const view = render(<RevisionDiff previous={old} current={{ ...current, unavailable: true }} />);
  expect(view.container.textContent).toBe("");
  for (const previous of others) {
    view.rerender(<RevisionDiff previous={previous} current={current} />);
    expect(view.container.textContent).toBe("");
  }
});

it("对账净差按整数分显示，零和负数不同，存在待复核时不采纳暂存净差", async () => {
  const group = { store: "店", date: "2026-01-01", doc_no: "0001", status: "matched", flow_rows: [2],
    ledger_rows: [2], flow_cents: 100, ledger_cents: 100, diff_cents: 0 };
  const data = { groups: [group], needs_review: false, review_rows: [], net_difference_cents: 0 };
  const changed = { ...data, groups: [{ ...group, status: "amount_diff", flow_cents: 99, diff_cents: -1 }],
    net_difference_cents: -1 };
  const diff = await show(job(1, data, "recon"), job(2, changed, "recon"));
  expect(line(diff, "净差")).toContain("0.00 元 → -0.01 元");
  expect(diff.textContent).toContain("第 1 组");
});

it("对账未确认或精度不足的金额不展示成已确认值", async () => {
  const pending = { groups: [{ status: "needs_review" }], needs_review: false,
    net_difference_cents: 987654, review_rows: [{ amount_cents: 88 }] };
  const invalid = { groups: [{ status: "matched" }], needs_review: false, review_rows: [],
    net_difference_cents: Number.MAX_SAFE_INTEGER + 1 };
  const diff = await show(job(1, pending, "recon"), job(2, invalid, "recon"));
  expect(line(diff, "净差")).toContain("待复核");
  expect(line(diff, "净差")).toContain("无法核对");
  expect(diff.textContent).not.toContain("876.54");
  expect(diff.textContent).not.toContain("未变更任何内容");
});

it("会议纪要对比决议、负责人和日期，只显示位置和变更字段，隐藏原文和来源摘录", async () => {
  const action = { index: 1, text: "绝不复述行动正文", owner: "甲", due: "待补", source_quote: "绝不复述摘录" };
  const a = { title: "例会", actions: [action], decisions: ["绝不复述决议"] };
  const b = { title: "现场例会", actions: [{ ...action, owner: "乙", due: "2027-01-01" }], decisions: ["绝不复述新决议"] };
  const diff = await show(job(1, a, "minutes"), job(2, b, "minutes"));
  for (const value of ["会议标题", "决议", "第 1 条", "责任人", "截止日期"]) expect(diff.textContent).toContain(value);
  expect(diff.textContent).not.toContain("绝不复述");
});

it("未知结构和缺项明确提示，长文本、路径及未知字段不进入页面", async () => {
  const diff = await show(job(1), job(2, weekly({ title: "长".repeat(60000), fields: {
    补充说明: "C:\\演示\\绝对路径\\材料.txt", 未知字段: "不展示原始 JSON", 本期完成率: null,
  } })));
  expect(line(diff, "第 2 页")).toContain("无法核对");
  expect(line(diff, "第 2 页")).not.toContain("未变");
  expect(diff.textContent!.length).toBeLessThan(1500);
  for (const value of ["绝对路径", "不展示原始", "未知字段", "长长长长"]) expect(diff.textContent).not.toContain(value);
});

it("大表仅渲染少量明细，并提示没有核对或未展开的范围", async () => {
  const rows = Array.from({length: 5000}, (_, i) => ({store: "店", date: "日期", doc_no: String(i),
    status: "matched", flow_rows: [i+1], ledger_rows: [i+1], flow_cents: 2, ledger_cents: 2, diff_cents: 0 }));
  const table = (groups: unknown[]) => ({groups, net_difference_cents: 0, review_rows: [], needs_review: false});
  const diff = await show(job(1, table(rows), "recon"),
    job(2, table(rows.map(r => ({...r, status: "amount_diff", diff_cents: 1}))), "recon"));
  expect(diff.textContent).toContain("5000");
  expect(diff.textContent).toContain("仅");
  expect(diff.querySelectorAll("li").length).toBeLessThan(26);
});

it("同样缺失的分项数据、无法解释的百分比或照片数量不能说成未变", async () => {
  const partial = { pages: pages.map(page => {
    if (page.index === 2) return { ...page, fields: { ...page.fields, 本期完成率: "未记录" } };
    if (page.index === 3) return { ...page, fields: { 分项1名称: "水电" } };
    if (page.index === 4) return { ...page, fields: { 图片数量: "1" } };
    return page;
  }) };
  const diff = await show(job(1, partial), job(2, partial));
  for (const page of [2, 3, 4]) {
    expect(line(diff, "第 " + page + " 页")).toContain("无法核对");
    expect(line(diff, "第 " + page + " 页")).not.toContain("未变");
  }
});

it("整数分在安全整数边界仍精确，缺失的一侧和零元分开", async () => {
  const group = { store: "店", date: "日期", doc_no: "001", status: "flow_only", flow_rows: [2],
    ledger_rows: [], flow_cents: 1, ledger_cents: null, diff_cents: 1 };
  const data = { groups: [group], needs_review: false, review_rows: [], net_difference_cents: 1 };
  const value = Number.MAX_SAFE_INTEGER;
  const max = { ...data, net_difference_cents: value, groups: [{ ...group, flow_cents: value, diff_cents: value }] };
  const diff = await show(job(1, data, "recon"), job(2, max, "recon"));
  expect(line(diff, "净差")).toContain("0.01 元 → 90071992547409.91 元");
  expect(line(diff, "对账明细")).not.toContain("台账 0.00 元");
});

it("技能和成果类型变化只比较共同字段，不按同一页或同一组错误配对", async () => {
  const diff = await show(job(1), job(2, { title: "新标题", decisions: ["合成"], actions: [] }, "minutes"));
  expect(line(diff, "技能版本")).toContain("已切换技能");
  expect(line(diff, "成果类型")).toContain("格式不同");
  expect(diff.textContent).not.toContain("第 2 页");
  expect(diff.textContent).not.toContain("新标题");
});

it("切换另一份历史稿时重新收起，无法访问的版本不保留旧对比", async () => {
  const page = render(<RevisionDiff previous={job(1)} current={job(3)} />);
  fireEvent.click(screen.getByText("版本差异"));
  await screen.findByText("成果摘要");
  page.rerender(<RevisionDiff previous={job(2)} current={job(3)} />);
  expect((screen.getByTestId("revision-diff") as HTMLDetailsElement).open).toBe(false);
  expect(screen.queryByText("成果摘要")).toBeNull();
  page.rerender(<RevisionDiff previous={job(2)} current={{ ...job(3), unavailable: true }} />);
  expect(page.container.textContent).toBe("");
});

it("未归档任务仍需核对由进度表带入的项目，不能把其他项目当作相同任务", () => {
  const previous = job(1);
  const current = job(2, { title: "无归档的会议", actions: [], decisions: ["合成"] }, "minutes");
  for (const draft of [previous, current]) {
    draft.head.project = "";
    draft.options.project = "";
  }
  const view = render(<RevisionDiff previous={previous} current={current} />);
  expect(view.container.textContent).toBe("");
});

it("照片位置引用发生变化时只报告变化，不显示引用文字", async () => {
  const current = { pages: pages.map(p => p.index === 4 ? { ...p, photos: ["密文照片引用", "现场照片 2"] } : p) };
  const diff = await show(job(1), job(2, current));
  expect(line(diff, "第 4 页")).toContain("照片引用");
  expect(diff.textContent).not.toContain("密文照片引用");
});

it("补齐单侧缺少的台账时，区分无记录和真实零元", async () => {
  const group = { store: "合成店", date: "日期", doc_no: "001", status: "flow_only", flow_rows: [2],
    ledger_rows: [], flow_cents: 0, ledger_cents: null, diff_cents: 0 };
  const before = { groups: [group], needs_review: false, review_rows: [], net_difference_cents: 0 };
  const after = { ...before, groups: [{ ...group, status: "matched", ledger_rows: [2], ledger_cents: 0 }] };
  const diff = await show(job(1, before, "recon"), job(2, after, "recon"));
  expect(line(diff, "对账明细")).toContain("台账 无记录 → 0.00 元");
});

it("宿主省略空复核行时，正常对账仍可对比净差和记录数", async () => {
  const a = { groups: [{status:"amount_diff"}], needs_review: false, net_difference_cents: -8000 };
  const diff = await show(job(1, a, "recon"), job(2, {...a,review_rows:[]}, "recon"));
  expect(line(diff, "净差")).toBe("净差-80.00 元");
  expect(line(diff, "待复核记录")).toContain("0 条");
});

it("空值和标记待复核的单据不能套用省略空数组的规则", async () => {
  const a = { groups: [{status:"amount_diff"}], needs_review: false, net_difference_cents: -8000 };
  const diff = await show(job(1, {...a,review_rows:null}, "recon"), job(2, {...a,needs_review:true}, "recon"));
  expect(line(diff, "净差")).toContain("无法核对 → 待复核");
  expect(line(diff, "待复核记录")).toContain("无法核对");
  expect(diff.textContent).not.toContain("-80.00 元");
});
