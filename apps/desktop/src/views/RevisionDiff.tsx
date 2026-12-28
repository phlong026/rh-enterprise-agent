import { useState } from "react";
import type { Job } from "../lib/trial";
import "./RevisionDiff.css";

type Fields = Record<string, unknown>;
type Visible = Job & { preview: Fields; skill: NonNullable<Job["skill"]> };
type Line = { label: string; details: string[] };
const unknown = "记录不足，无法核对";
const record = (v: unknown): v is Fields => !!v && typeof v === "object" && !Array.isArray(v);
const text = (v: unknown): v is string => typeof v === "string";
const present = (v: unknown): v is string => text(v) && !!v.trim();
const line = (label: string, ...details: string[]): Line => ({ label, details });
const arrow = (a: string, b: string) => a === b ? a : a + " → " + b;
const formats = { weekly: "pptx", recon: "xlsx", minutes: "docx" };
const names = { weekly: "项目周报", recon: "财务对账", minutes: "会议纪要" };

function visible(j: Job): j is Visible {
  if (j.unavailable || !j.skill || !present(j.sha256) || !record(j.preview)
    || !j.head || !j.options || !Array.isArray(j.head.files)
    || !present(j.head.id) || !Number.isSafeInteger(j.head.revision) || j.head.revision < 1
    || !text(j.head.project) || !text(j.options.project) || j.extension !== formats[j.skill.kind]) return false;
  const project = j.head.project;
  if ((j.options.project.trim() && j.options.project.trim() !== project)
    || (j.skill.project && j.skill.project !== project)) return false;
  const data = j.preview;
  switch (j.skill.kind) {
    case "weekly": {
      if (!Array.isArray(data.pages) || data.pages.length !== 6) return false;
      const cover = data.pages[0];
      return record(cover) && record(cover.fields) && present(cover.fields.项目)
        && (!project || cover.fields.项目 === project);
    }
    case "minutes": return text(data.title) && Array.isArray(data.actions);
    case "recon": return Array.isArray(data.groups) && data.groups.length > 0;
    default: return false;
  }
}

// 只允许短标题和页面备注原样展示。来源摘录、文件名和任意扩展字段不进入差异文本。
function shortValue(value: string) {
  if (value.length > 72 || ["/", "\\", "<", ">", "data:", "file:", "\n", "\r", "{", "}"]
    .some(part => value.toLowerCase().includes(part))) return null;
  return value || "未填写";
}
function changedText(label: string, before: string, after: string) {
  const a = shortValue(before), b = shortValue(after);
  return a && b ? label + "　" + a + " → " + b : label + "有变化，请切换版本核对";
}

function inputs(a: Job, b: Job): Line {
  const before = a.head.files, after = b.head.files;
  const n = Math.max(before.length, after.length);
  if (!before.length || !after.length || n > 3) return line("输入材料", unknown);
  const results: string[] = [];
  for (let i = 0; i < n; i++) {
    const x = before[i], y = after[i], label = "第 " + (i + 1) + " 份";
    if (!x || !y) results.push(label + (x ? "已移除" : "已新增"));
    else if (!present(x.sha256) || !present(y.sha256) || !present(x.name) || !present(y.name)
      || !Number.isSafeInteger(x.size) || !Number.isSafeInteger(y.size)) results.push(label + unknown);
    else if (x.sha256 !== y.sha256) results.push(label + "内容有变化");
    else if (x.size !== y.size) results.push(label + "大小与摘要不一致，无法核对");
    else if (x.name !== y.name) results.push(label + "名称变化，内容摘要相同");
  }
  return line("输入材料", results.length ? results.join("，") : n + " 份材料的名称和摘要未变");
}

function skillVersion(a: Visible, b: Visible) {
  const label = (j: Visible) => names[j.skill.kind] + (present(j.skill.version) && shortValue(j.skill.version)
    ? " v" + j.skill.version : "（版本未记录）");
  const version = arrow(label(a), label(b));
  const changed = !present(a.skill.digest) || !present(b.skill.digest) ? "技能摘要无法核对" :
    a.skill.skill_id !== b.skill.skill_id ? "已切换技能" :
    a.skill.digest !== b.skill.digest ? "技能摘要有变化" : "技能摘要相同";
  return line("技能版本", version + " · " + changed);
}

const pageKinds = ["cover", "overall", "breakdown", "photos", "deviation", "next_week"];
const itemFields = Array.from({ length: 8 }, (_, i) => ["名称", "权重", "完成率"].map(key => "分项" + (i + 1) + key)).flat();
const pageFields = [
  ["项目", "周期"], ["本期完成率", "上期完成率", "计划完成率", "较上期", "较计划"],
  itemFields, ["图片数量", "缺项"], ["计划偏差", "上期对比", "偏差说明"], ["下周安排"],
];

function slide(job: Visible, i: number) {
  const page = (job.preview.pages as unknown[])[i];
  if (!record(page) || page.index !== i + 1 || page.kind !== pageKinds[i] || !text(page.title)
    || !record(page.fields) || !Array.isArray(page.photos) || page.photos.length > 2
    || !page.photos.every(text) || (i !== 3 && page.photos.length)) return null;
  return { title: page.title, fields: page.fields, photos: page.photos.length, refs: page.photos };
}

// 按宿主的百分比与有符号百分点格式检查，只展示原值，不在界面重新计算。
function validMetric(key: string, value: string) {
  const rate = key.endsWith("完成率") || key.endsWith("权重");
  const points = ["较上期", "较计划", "计划偏差", "上期对比"].includes(key);
  if (!rate && !points) return true;
  const suffix = rate ? "%" : " 个百分点";
  if (value.length > 16 || !value.endsWith(suffix)) return false;
  const raw = value.slice(0, -suffix.length);
  if (points && raw[0] !== "+" && raw[0] !== "-") return false;
  const number = points ? raw.slice(1) : raw;
  const parts = number.split(".");
  return parts.length <= 2 && (parts[1]?.length ?? 0) <= 2 && Number(number) <= 100
    && parts.every(s => !!s && [...s].every(c => c >= "0" && c <= "9"));
}

function comparePage(a: Visible, b: Visible, i: number): Line {
  const label = "第 " + (i + 1) + " 页", x = slide(a, i), y = slide(b, i);
  if (!x || !y) return line(label, unknown);
  const details: string[] = [];
  if (x.title !== y.title) details.push(changedText("标题", x.title, y.title));
  const noteA = x.fields.补充说明 === undefined ? "" : x.fields.补充说明;
  const noteB = y.fields.补充说明 === undefined ? "" : y.fields.补充说明;
  let missing = !text(noteA) || !text(noteB);
  if (text(noteA) && text(noteB) && noteA !== noteB) details.push(changedText("备注", noteA, noteB));
  const keys = pageFields[i];
  const other: string[] = [];
  for (const page of [x, y]) {
    if (Object.keys(page.fields).some(k => k !== "补充说明" && !keys.includes(k))) missing = true;
    if (i === 2) {
      const count = Object.keys(page.fields).filter(k => k !== "补充说明").length;
      if (!count || count % 3 || keys.slice(0, count).some(k => !present(page.fields[k]))) missing = true;
    }
    if (i === 3 && page.fields.图片数量 !== String(page.photos)) missing = true;
  }
  for (const key of keys) {
    const before = x.fields[key], after = y.fields[key];
    if (i === 2 || key === "缺项") {
      if (before === undefined && after === undefined) continue;
      if (before === undefined && text(after) || after === undefined && text(before)) {
        other.push(key);
        continue;
      }
    }
    if (!present(before) || !present(after) || !validMetric(key, before) || !validMetric(key, after)) {
      missing = true;
      continue;
    }
    if (before === after) continue;
    if (i === 1 || i === 4 && key !== "偏差说明") details.push(changedText(key, before, after));
    else other.push(key);
  }
  if (i === 3) {
    const check = (job: Visible, count: number) => {
      const photos = job.head.files.slice(1);
      return photos.length === count && photos.every(f => present(f.sha256));
    };
    if (!check(a, x.photos) || !check(b, y.photos)) missing = true;
    else if (x.photos !== y.photos || a.head.files.slice(1).some((f, n) => f.sha256 !== b.head.files[n + 1].sha256)) {
      other.push("照片内容或顺序");
    }
    if (x.photos === y.photos && x.refs.some((name, n) => name !== y.refs[n])) other.push("照片引用");
  }
  if (other.length) details.push(other.join("、") + "有变化");
  if (missing) details.push("部分字段无法核对");
  return line(label, ...(details.length ? details : ["标题、备注和已核对内容未变"]));
}

const scanLimit = 200, detailLimit = 6;
function positions(label: string, unit: string, before: unknown, after: unknown,
  compare: (x: unknown, y: unknown, index: number) => string): Line {
  if (!Array.isArray(before) || !Array.isArray(after)) return line(label, unknown);
  const count = Math.max(before.length, after.length);
  const details = [arrow(before.length + " " + unit, after.length + " " + unit)];
  let changes = 0;
  for (let i = 0; i < Math.min(count, scanLimit); i++) {
    const change = i >= before.length ? "新增" : i >= after.length ? "移除" : compare(before[i], after[i], i);
    if (change && changes++ < detailLimit) details.push("第 " + (i + 1) + " " + unit + " · " + change);
  }
  if (count > scanLimit) details.push("仅核对前 " + scanLimit + " " + unit + "，其余请切换版本查看");
  if (changes > detailLimit) details.push("仅列出前 " + detailLimit + " 处差异或待核对项");
  if (!changes && count && count <= scanLimit) details.push("已核对字段未变");
  return line(label, ...details);
}

// 使用整数分拆分元、角、分，不经过浮点金额或错误地把待复核视为零。
function money(cents: unknown) {
  if (typeof cents !== "number" || !Number.isSafeInteger(cents)) return "无法核对";
  const digits = String(Math.abs(cents)).padStart(3, "0");
  return (cents < 0 ? "-" : "") + digits.slice(0, -2) + "." + digits.slice(-2) + " 元";
}

const statuses = ["matched", "amount_diff", "flow_only", "ledger_only", "needs_review"];
function reviewCount(p: Fields) {
  // ReconResult 序列化时省略空数组。只有明确无需复核时才可把缺项读成零条。
  if (Array.isArray(p.review_rows)) return p.review_rows.length;
  if (p.review_rows === undefined && p.needs_review === false &&
      Array.isArray(p.groups) && !p.groups.some(g => record(g) && g.status === "needs_review")) return 0;
  return null;
}
function net(p: Fields) {
  const groups = p.groups as unknown[];
  const count = reviewCount(p);
  if (p.needs_review === true || (count !== null && count > 0)
    || groups.some(g => record(g) && g.status === "needs_review")) return "待复核";
  if (p.needs_review !== false || count === null
    || !groups.every(g => record(g) && text(g.status) && statuses.includes(g.status))) return "无法核对";
  return money(p.net_difference_cents);
}

function groupAmount(group: Fields, field: string) {
  if (field === "diff_cents") return money(group[field]);
  const flow = field === "flow_cents";
  const rows = group[flow ? "flow_rows" : "ledger_rows"];
  if (!Array.isArray(rows)) return "无法核对";
  if (group.status === (flow ? "ledger_only" : "flow_only")) {
    return !rows.length && group[field] === null ? "无记录" : "无法核对";
  }
  return rows.length === 1 ? money(group[field]) : "无法核对";
}

function groupDiff(x: unknown, y: unknown) {
  if (!record(x) || !record(y)) return unknown;
  const keys = ["store", "date", "doc_no"];
  if (keys.some(key => !text(x[key]) || !text(y[key]))) return unknown;
  if (keys.some(key => x[key] !== y[key])) return "单据或排列顺序有变化";
  if (!text(x.status) || !text(y.status) || !statuses.includes(x.status) || !statuses.includes(y.status)) return unknown;
  const changes: string[] = [];
  if (x.status !== y.status) changes.push("分类变化");
  if (x.status === "needs_review" || y.status === "needs_review") return [...changes, "待复核"].join("，");
  for (const [field, title] of [["flow_cents", "流水"], ["ledger_cents", "台账"], ["diff_cents", "差额"]]) {
    const a = groupAmount(x, field), b = groupAmount(y, field);
    if (a === "无法核对" || b === "无法核对") changes.push(title + "无法核对");
    else if (a !== b) changes.push(title + " " + arrow(a, b));
  }
  return changes.join("，");
}

function actionDiff(x: unknown, y: unknown, i: number) {
  if (!record(x) || !record(y) || x.index !== i + 1 || y.index !== i + 1) return unknown;
  const changes = [];
  for (const [field, name] of [["text", "内容"], ["owner", "责任人"], ["due", "截止日期"], ["source_quote", "来源摘录"]]) {
    if (!text(x[field]) || !text(y[field])) changes.push(name + "无法核对");
    else if (x[field] !== y[field]) changes.push(name + "有变化");
  }
  return changes.join("，");
}

function compare(a: Visible, b: Visible) {
  const common = [inputs(a, b), skillVersion(a, b), line("成果摘要", a.sha256 === b.sha256 ? "SHA-256 相同" : "SHA-256 有变化")];
  const x = a.preview, y = b.preview;
  if (a.skill.kind !== b.skill.kind) return [...common, line("成果类型", "格式不同，仅对比输入、技能和成果摘要")];
  if (a.skill.kind === "weekly") return [...common, ...pageKinds.map((_, i) => comparePage(a, b, i))];
  if (a.skill.kind === "minutes") return [...common,
    line("会议标题", !present(x.title) || !present(y.title) ? unknown : x.title === y.title ? "标题未变" : "标题有变化"),
    positions("决议", "条", x.decisions, y.decisions, (v, w) =>
      !text(v) || !text(w) ? unknown : v === w ? "" : "决议内容或顺序有变化"),
    positions("行动项", "条", x.actions, y.actions, actionDiff),
  ];
  const before = reviewCount(x), after = reviewCount(y);
  return [...common, line("净差", arrow(net(x), net(y))),
    positions("对账明细", "组", x.groups, y.groups, groupDiff),
    line("待复核记录", before !== null && after !== null
      ? arrow(before + " 条", after + " 条") : unknown),
  ];
}

function Comparison({ previous, current }: { previous: Visible; current: Visible }) {
  const [open, setOpen] = useState(false);
  return <details className="revision-diff" data-testid="revision-diff" onToggle={e => setOpen(e.currentTarget.open)}>
    <summary><strong>版本差异</strong><span>V{previous.head.revision} → V{current.head.revision}</span></summary>
    {open && <div className="revision-content">
      <p>从所选历史稿到当前稿。按位置核对结构化内容，未比较文件排版。</p>
      <ul>{compare(previous, current).map(row => <li key={row.label}>
        <strong>{row.label}</strong><div>{row.details.map((detail, i) => <p key={i}>{detail}</p>)}</div>
      </li>)}</ul>
    </div>}
  </details>;
}

export default function RevisionDiff({ current, previous }: { current: Job; previous: Job }) {
  if (!visible(previous) || !visible(current) || previous.head.id !== current.head.id
    || previous.head.project !== current.head.project || previous.head.revision >= current.head.revision) return null;
  // 未归档周报可由进度表带入项目，不能只以空的归档名判等。
  const project = (job: Visible) => job.skill.kind === "weekly" ? slide(job, 0)?.fields.项目 : job.head.project;
  const priorProject = project(previous);
  if (priorProject === undefined || priorProject !== project(current)) return null;
  return <Comparison key={[current.head.id, previous.head.revision, current.head.revision].join("-")}
    current={current} previous={previous} />;
}
