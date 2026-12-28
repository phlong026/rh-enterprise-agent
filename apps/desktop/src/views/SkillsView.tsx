import { useEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import {
  activateTrialSkill, disableTrialSkill, inspectTrialSkill, installTrialSkill,
  inspectTrialSkillFolder, installTrialSkillFolder, openTrialSkillRoot, type FolderInspection,
  listTrialSkills, pinTrialSkill, readSkillFile, sampleSkillPackage, scanHealth, skillCopyKey, syncEnterpriseSkills,
  type ScanHealth, type SkillInspection,
  type SampleSkillKind, type SkillKind, type SkillUpload, type TrialSkill, type TrialSkillState, type WorkflowStep,
} from "../lib/skillRuntime";
import "./SkillsView.css";
import SkillBodyReader from "./SkillsViewBody";

type Props = {
  onUse?: (skill: TrialSkill) => boolean | void;
  onChange?: (rows: TrialSkill[]) => void;
  copyWarnings?: [CopyWarnings, Dispatch<SetStateAction<CopyWarnings>>];
  managed?: boolean;
  scope?: string;
  offline?: boolean;
  isolated?: Record<string, string>;
};
type InventoryLine = { filename: string; verdict: string; detail: string };
type ExistingNotice = Pick<InventoryLine, "verdict" | "detail">;
export type CopyWarnings = Map<string, ExistingNotice>;
type Review = {
  item: TrialSkill;
  current: TrialSkill | undefined;
  upload?: SkillUpload | { ticket: string | null };
  duplicate?: ExistingNotice;
  rollback?: boolean;
};
const sourceNames = { builtin: "内置", enterprise: "企业", personal: "个人" };
const stateNames: Record<TrialSkillState, string> = {
  active: "可使用", installed: "已安装", standby: "历史版本", disabled: "已停用",
  pending_activation: "待生效", quarantined: "已隔离", needs_recheck: "待复核",
};
const actions = { weekly: "生成项目周报", recon: "核对流水与台账", minutes: "整理会议纪要" };

function existingNotice(check: SkillInspection["existing"]): ExistingNotice {
  const prefix = check?.state === "quarantined" ? "已隔离 · " : check?.state === "disabled" ? "已停用 · " : "";
  switch (check?.verification) {
    case "copy_invalid": return {verdict: prefix + "副本异常", detail: "本机副本缺失、不可读或内容不符。请联系管理员恢复备份，或检查原包后导入新版本。"};
    case "receipt_invalid": return {verdict: prefix + "回执异常", detail: "请在“我的技能”中核对版本。已生效的版本需先停用，再重新申请生效。"};
    case "scan_unavailable": return {verdict: prefix + "扫描不可用", detail: "请重启客户端，待扫描器恢复后重新核验。"};
    case "unconfirmed": return {verdict: prefix + "生效未确认", detail: "请先刷新目录，核对版本后再手动申请生效。"};
    case "verified": {
      switch (check.state) {
        case "active": return {verdict: "已生效", detail: "本机副本和生效回执已核对。"};
        case "installed": return {verdict: "已安装 · 待启用", detail: "本机副本已核对。请在“我的技能”中确认版本并申请生效。"};
        case "disabled": return {verdict: "已停用", detail: "如需使用，请在“我的技能”中手动启用。"};
        case "standby": return {verdict: "历史版本", detail: "请在“我的技能”中核对当前版本，按需确认切换或回退。"};
        case "quarantined": return {verdict: "已隔离", detail: "本次检查不解除隔离。请在“我的技能”中找到对应版本，核对原因后选择“重新核验”。"};
        case "pending_activation": return {verdict: "生效未确认", detail: "请刷新目录，核对实际生效版本。"};
      }
    }
  }
  return {verdict: "待核对", detail: "目录中有同版本记录，缺少本机副本的核验结果。请刷新目录并重新预检。"};
}

const examples: { kind: SampleSkillKind; label: string; detail: string }[] = [
  { kind: "weekly", label: "项目周报", detail: "核对进度和现场照片，生成六页周报" },
  { kind: "recon", label: "收款复核", detail: "核对流水与台账，净差达到 50 元时提醒" },
  { kind: "minutes", label: "例会纪要", detail: "整理行动项，标出缺少责任人的事项" },
  { kind: "weekly-v2", label: "周报升级包", detail: "先启用第一版，再比较第 5 页和进度阈值" },
  { kind: "needs-adaptation", label: "缺少依赖示例", detail: "演示预检拒绝，不能安装" },
];

function Glyph({ icon }: { icon: SkillKind | "pin" | "search" | "add" }) {
  const content = {
    weekly: <><rect x="3" y="4" width="18" height="12" rx="1.5" /><path d="M12 16v5m-4 0 4-5 4 5M12 2v2" /></>,
    recon: <><rect x="5" y="2.5" width="14" height="19" rx="2" /><path d="M8.5 6.5h7M8.5 11h.3m3 0h.3m3 0h.3m-6.9 3.5h.3m3 0h.3m3 0h.3m-6.9 3.5h.3m3 0h.3m3 0h.3" /></>,
    minutes: <><rect x="9" y="2" width="6" height="13" rx="3" /><path d="M5.5 10a6.5 8 0 0 0 13 0M12 18v4m-4 0h8" /></>,
    pin: <path d="m14 3 7 7-2 2-1.5-.5-4.2 4.2.2 3.1-1.3 1.3-8.3-8.3 1.3-1.3 3.1.2 4.2-4.2L12 5ZM8 16l-5 5" />,
    search: <><circle cx="10.5" cy="10.5" r="7" /><path d="m16 16 5 5" /></>,
    add: <path d="M12 4v16M4 12h16" />,
  };
  return <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">{content[icon]}</svg>;
}

function stepDescription(step: WorkflowStep) {
  switch (step.tool) {
    case "require_columns": return "检查表格 " + step.source + " 的列名，须包含" + step.columns.join("、");
    case "require_photos": return "检查现场照片，至少 " + step.count + " 张";
    case "set_slide": return ["设置第 " + step.page + " 页", step.title, step.note, "保留手动编辑"].filter(Boolean).join(" · ");
    case "check_variance": {
      const cents = String(step.limit_cents).padStart(3, "0");
      return "净差绝对值达到或超过 " + cents.slice(0, -2) + "." + cents.slice(-2) + " 元时提醒复核，重复单据待复核时跳过";
    }
    case "check_progress": return "落后计划达到或超过 " + step.lag_pp + " 个百分点时提醒复核";
    case "check_owners": return "检查行动项是否缺少责任人";
    case "add_checklist": return "加入审核清单 · " + step.text;
  }
}

function Steps({ steps, previous = false }: { steps: WorkflowStep[]; previous?: boolean }) {
  return <section className="skill-steps">
    <strong>{previous ? "原版本的本机步骤" : "本机执行步骤"} · {steps.length} 项</strong>
    {steps.length === 0 ? <p>只运行内置办公动作。</p> : <ol>
      {steps.map((step, i) => <li key={i} data-testid="workflow-step">{stepDescription(step)}</li>)}
    </ol>}
  </section>;
}

function Meta({ row, before }: { row: TrialSkill; before?: TrialSkill }) {
  const removed = before?.files.filter(([name]) => !row.files.some(([n]) => n === name)) ?? [];
  return <div className="skill-meta">
    <dl>
      <dt>来源与许可</dt><dd>{sourceNames[row.source]} · {row.license}</dd>
      {row.project && <><dt>适用项目</dt><dd>仅限 {row.project}</dd></>}
      <dt>本机动作</dt><dd>{actions[row.kind]} · 内置办公处理器</dd>
      <dt>可读范围</dt><dd>本次任务选定的文件和技能包内文本</dd>
      {row.title && <><dt>成果标题</dt><dd>{row.title}</dd></>}
      {row.note && <><dt>附加备注</dt><dd className="skill-note">{row.note}</dd></>}
      <dt>整包摘要</dt><dd><code>{row.digest}</code></dd>
      {row.receipt && <>
        <dt>装载回执</dt><dd>{row.receipt.executor} · {new Date(row.receipt.loaded_at).toLocaleString("zh-CN")}<br /><code>{row.receipt.request_id}</code></dd>
      </>}
    </dl>
    {!!row.resource_rights?.length && <section className="resource-rights">
      <strong>资源归属与使用范围</strong>
      <p className="skill-protection">仅供个人本机只读。以下内容由导入者声明，不赋予对外发布权限。</p>
      {row.resource_rights.map(resource => <dl key={resource.path}>
        <dt>{resource.path === row.master ? "周报母版" : "资源"}</dt><dd>{resource.path} · {resource.bytes.toLocaleString("zh-CN")} 字节</dd>
        <dt>归属方</dt><dd>{resource.owner}</dd>
        <dt>许可声明</dt><dd>{resource.license} · {resource.distribution === "granted" ? "声明可分发" : "仅限内部"}</dd>
        <dt>依据编号</dt><dd>{resource.evidence}</dd>
        {resource.derived_from && <><dt>衍生自</dt><dd>{resource.derived_from}</dd></>}
        <dt>资源摘要</dt><dd><code>{resource.sha256}</code></dd>
      </dl>)}
    </section>}
    {(!!row.workflow?.length || !!before?.workflow?.length) && <>
      {before && <Steps previous steps={before.workflow ?? []} />}
      <Steps steps={row.workflow ?? []} />
      <p className="skill-protection">技能步骤、审核文字和参考文件只留在本机，不会发送给模型。警示和审核清单在另存前需逐项确认。</p>
    </>}
    {row.files.length > 0 && <details open={!!before}>
      <summary>资源清单 · {row.files.length} 个文件</summary>
      <ul>
        {row.files.map(([name, size]) => {
          const prior = before?.files.find(([n]) => n === name);
          return <li key={name}>{name} · {size.toLocaleString("zh-CN")} 字节
            {before && (!prior ? " · 新增" : prior[1] !== size ? " · 大小变化" : "")}
          </li>;
        })}
        {removed.map(([name]) => <li key={name}>{name} · 移除</li>)}
      </ul>
    </details>}
  </div>;
}

function newer(a: string, b: string) {
  const parts = b.split(".").map(Number);
  for (const [i, n] of a.split(".").map(Number).entries()) {
    if (n !== parts[i]) return n > parts[i];
  }
  return false;
}

type CardProps = {
  versions: TrialSkill[];
  warnings: ReadonlyMap<string, ExistingNotice>;
  scope?: string;
  busy: boolean;
  onUse?: Props["onUse"];
  onReview: (review: Review) => void;
  mutate: (operation: () => Promise<TrialSkill[]>, success: string) => void;
};

function SkillCard({ versions, scope, busy, onUse, onReview, mutate, warnings }: CardProps) {
  const current = versions.find((v) => v.state === "active") ?? versions.find((v) => v.state === "disabled");
  const row = current ?? versions[0];
  const warning = row.source === "personal" ? warnings.get(skillCopyKey(scope, row)) : undefined;
  const id = row.skill_id;
  const pinText = row.pinned ? "取消固定" : "固定";
  const reader = (item: TrialSkill) => scope && !busy &&
    <SkillBodyReader key={JSON.stringify([scope, item.source, item.skill_id, item.version, item.digest, item.activation_id, item.state])}
      row={item} scope={scope} />;
  const enable = (item: TrialSkill) => mutate(() => activateTrialSkill(item), "技能已生效，可在新任务中选用");
  return <li className="skill-card" data-testid={"skill-" + id}>
    <div className="skill-card-head">
      <span className="skill-glyph"><Glyph icon={row.kind} /></span>
      <div className="skill-label">
        <h2>{row.name}</h2>
        <p>{row.project && <strong>{row.project} · </strong>}{row.description || actions[row.kind]}</p>
      </div>
      <button type="button" className="skill-pin" data-testid={"pin-" + id} disabled={busy}
        aria-pressed={row.pinned} aria-label={pinText + row.name} title={pinText}
        onClick={() => mutate(() => pinTrialSkill(row), row.pinned ? "已取消固定" : "已固定到列表前面")}>
        <Glyph icon="pin" />
      </button>
    </div>
    <div className="skill-line">
      <span>{sourceNames[row.source]} · v{row.version}</span>
      <span data-testid={"state-" + id} className={"skill-state is-" + (warning ? "quarantined" : row.state)}>{warning?.verdict ?? stateNames[row.state]}</span>
      {row.state === "active" && !warning && onUse && <button disabled={busy} className="skill-link" data-testid={"use-" + id}
        onClick={() => onUse(row)}>选用</button>}
      {row.state === "active" && <button data-testid={"toggle-" + id} disabled={busy || row.mandatory}
        title={row.mandatory ? "企业强制技能不可停用，请联系管理员" : undefined}
        onClick={() => mutate(() => disableTrialSkill(row), "技能已停用，原装载回执已撤销")}>停用</button>}
      {row.state === "disabled" && <button disabled={busy} data-testid={"toggle-" + id} onClick={() => enable(row)}>启用</button>}
      {row.state === "installed" && <button disabled={busy} className="skill-link" data-testid={"activate-" + id}
        onClick={() => enable(row)}>申请生效</button>}
      {row.state === "quarantined" && <button disabled={busy} onClick={() => onReview({ item: row, current })}>重新核验</button>}
    </div>
    {row.reason && <p className="skill-warning">{row.reason}</p>}
    {warning && <p className="skill-warning">{warning.detail}</p>}
    {reader(row)}
    <details className="skill-details"><summary>权限与版本详情</summary><Meta row={row} /></details>
    {versions.filter((v) => v !== row).map((v) => {
      const rollback = !!current && newer(current.version, v.version);
      const issue = v.source === "personal" ? warnings.get(skillCopyKey(scope, v)) : undefined;
      return <div className="skill-history" key={v.digest}>
        <div className="skill-line">
          <span>v{v.version} · {issue?.verdict ?? stateNames[v.state]}</span>
          <button disabled={busy || v.state === "pending_activation"} className="skill-link"
            onClick={() => onReview({ item: v, current, rollback })}>
            {v.state === "quarantined" ? "重新核验" : rollback ? "回退到" : current ? "升级到" : "启用"} {v.version}
          </button>
        </div>
        {v.reason && <p className="skill-warning">{v.reason}</p>}
        {issue && <p className="skill-warning">{issue.detail}</p>}
        {reader(v)}
      </div>;
    })}
  </li>;
}

export default function SkillsView(props: Props) {
  if (props.isolated && (!props.managed || !props.offline)) {
    return <section className="skills-page"><h1 data-testid="view-title">本地技能</h1>
      <p role="alert" className="skill-warning">隔离授权状态异常，请退出企业并重新核对。</p>
    </section>;
  }
  // 切换工作区时清除所选文件、样例和待确认的操作。
  return <SkillCatalog key={JSON.stringify([props.scope, props.managed, props.offline, props.isolated])} {...props} />;
}

function SkillCatalog({ onUse, onChange, copyWarnings, managed = false, offline = false, isolated, scope }: Props) {
  const folderScope = managed ? scope && scope !== "local" ? scope : undefined : "local";
  const [showImport, setShowImport] = useState(false);
  const [showExamples, setShowExamples] = useState(false);
  const [tab, setTab] = useState<"enterprise" | "personal">("enterprise");
  const [query, setQuery] = useState("");
  const [rows, setRows] = useState<TrialSkill[]>([]);
  const [busy, setBusy] = useState(false);
  const [loading, setLoading] = useState(true);
  const [inventory, setInventory] = useState<InventoryLine[]>([]);
  const localWarnings = useState<CopyWarnings>(() => new Map());
  const [warnings, setWarnings] = copyWarnings ?? localWarnings;
  const inventoryInput = useRef<HTMLInputElement>(null);
  const [review, setReview] = useState<Review | null>(null);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [scan, setScan] = useState<ScanHealth | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const generation = useRef(0);
  const [refresh, setRefresh] = useState(0);

  // 只接受与宿主验签回执中整包摘要一致的企业版本，连同变更后返回的清单一起限制。
  function authorized(all: TrialSkill[]) {
    return isolated ? all.filter(item => item.source === "enterprise" && !!item.digest
      && isolated[item.skill_id] === item.digest) : all;
  }

  useEffect(() => {
    const request = ++generation.current;
    setLoading(true);
    listTrialSkills().then((all) => {
      if (request === generation.current) setRows(authorized(all));
    }).catch((err) => {
      if (request === generation.current) {
        setRows([]);
        setError(String(err));
      }
    }).finally(() => { if (request === generation.current) setLoading(false); });
    return () => { generation.current++; };
  }, [managed, refresh]);

  async function perform(task: () => Promise<void>) {
    if (busy) return;
    setBusy(true);
    setNotice("");
    setError("");
    generation.current++;
    setLoading(false);
    try {
      await task();
    } catch (err) {
      setError(String(err));
      setReview(null);
      setRefresh((n) => n + 1);
    } finally {
      setBusy(false);
    }
  }

  function mutate(operation: () => Promise<TrialSkill[]>, success: string) {
    void perform(async () => {
      const request = generation.current;
      const all = authorized(await operation());
      if (request !== generation.current) return;
      setRows(all);
      setReview(null);
      setNotice(success);
      onChange?.(all);
    });
  }

  function checkDuplicate({item, duplicate, existing}: SkillInspection) {
    if (!duplicate) return undefined;
    // 旧宿主的“已生效”没有对应的生效编号，不能替某一份已知异常的回执解锁。
    if (existing?.state === "active" && existing.verification === "verified" && !existing.activation_id) {
      existing = undefined;
    }
    const notice = existingNotice(existing);
    if (item.source !== "personal") return notice;
    const listed = rows.find(row => row.source === "personal" && row.skill_id === item.skill_id &&
      row.version === item.version && row.digest === item.digest);
    const key = skillCopyKey(scope, item, existing?.activation_id ?? listed?.activation_id);
    setWarnings(previous => {
      const next = new Map(previous);
      if (existing?.verification === "verified") next.delete(key);
      else next.set(key, notice);
      // 目录在预检期间被另一窗口切换。新的回执不能为旧卡片解锁。
      if (listed && existing && (key !== skillCopyKey(scope, listed) || existing.state !== listed.state)) {
        next.set(skillCopyKey(scope, listed), existingNotice(undefined));
      }
      return next;
    });
    return notice;
  }

  function select(read: () => Promise<SkillUpload | FolderInspection | null>) {
    void perform(async () => {
      const request = generation.current;
      setReview(null);
      setShowImport(false);
      const picked = await read();
      if (!picked || request !== generation.current) return;
      const result = "ticket" in picked ? picked : await inspectTrialSkill(picked);
      if (request !== generation.current) return;
      const { item, current_version } = result;
      const duplicate = checkDuplicate(result);
      if ("ticket" in picked && !duplicate && !picked.ticket) throw new Error("预检已失效，请重新选择技能文件夹");
      const upload = "ticket" in picked ? { ticket: picked.ticket } : picked;
      setShowExamples(false);
      const current = duplicate ? undefined : rows.find((r) => r.skill_id === item.skill_id && r.version === current_version);
      setReview({ item, upload, current, duplicate });
    });
  }

  function inspectBatch(files: File[]) {
    void perform(async () => {
      const request = generation.current;
      setInventory([]);
      setReview(null);
      if (files.length > 30) throw new Error("每次最多盘点 30 个技能包");
      const results: InventoryLine[] = [];
      for (const file of files) {
        try {
          const upload = await readSkillFile(file);
          if (request !== generation.current) return;
          const result = await inspectTrialSkill(upload);
          if (request !== generation.current) return;
          const { item } = result;
          const duplicate = checkDuplicate(result);
          const detail = [item.name, "v" + item.version, actions[item.kind], item.license, item.files.length + " 个文件", (item.workflow?.length ?? 0) + " 个步骤"].join(" · ");
          results.push(duplicate
            ? { filename: file.name, verdict: duplicate.verdict, detail: item.name + " v" + item.version + " · " + duplicate.detail }
            : item.state === "quarantined"
            ? { filename: file.name, verdict: "隔离待审", detail: item.reason || "请在扫描器可用后重新核验。" }
            : { filename: file.name, verdict: "可安装", detail });
        } catch (err) {
          if (request !== generation.current) return;
          const detail = String(err);
          const adapt = ["适配", "依赖", "缺少", "请选择"].some((v) => detail.includes(v));
          results.push({ filename: file.name, verdict: adapt ? "需适配" : "禁止导入", detail });
        }
      }
      setInventory(results);
    });
  }

  function confirm(r: Review) {
    if (r.upload) {
      const upload = r.upload;
      setQuery("");
      setTab("personal");
      mutate(() => {
        if ("filename" in upload) return installTrialSkill(upload, r.item.digest);
        if (!folderScope || !upload.ticket) throw new Error("请重新选择技能文件夹");
        return installTrialSkillFolder(folderScope, upload.ticket, r.item.digest);
      }, r.item.state === "quarantined"
        ? "已保存到我的技能。请核对状态并重新核验。" : "已安装到我的技能。申请生效后才能选用。");
    } else {
      mutate(() => activateTrialSkill(r.item, r.rollback), "已生效，当前使用 v" + r.item.version);
    }
  }

  const needle = query.trim().toLowerCase();
  const groups = new Map<string, TrialSkill[]>();
  for (const item of rows) {
    if ((item.source === "personal") !== (tab === "personal")) continue;
    const group = groups.get(item.skill_id) ?? [];
    group.push(item);
    groups.set(item.skill_id, group);
  }
  const visible = Array.from(groups.values()).filter((group) => group.some((s) =>
    [s.name, s.description || actions[s.kind], s.version, sourceNames[s.source]].some((v) => v.toLowerCase().includes(needle)),
  ));

  return <section className="skills-page" aria-busy={busy || loading}>
    <header className="skill-top">
      <h1 data-testid="view-title">本地技能</h1>
      <label className="skill-search"><Glyph icon="search" />
        <input type="search" value={query} onChange={(e) => setQuery(e.target.value)}
          data-testid="skill-search" aria-label="搜索技能" placeholder="搜索技能" />
      </label>
      {!isolated && <><input hidden type="file" ref={input} accept=".zip,.md" data-testid="skill-file"
        onChange={(e) => {
          const file = e.currentTarget.files?.[0];
          e.currentTarget.value = "";
          if (file) select(() => readSkillFile(file));
        }} />
      <button className="skill-primary" disabled={busy} aria-expanded={showImport} aria-controls="skill-import"
        onClick={() => { setShowImport((open) => !open); setShowExamples(false); setReview(null); }}>
        <Glyph icon="add" />从本地导入
      </button></>}
    </header>
    {!isolated && <section className="skill-samples" id="skill-import" aria-label="选择导入方式" hidden={!showImport}>
      <p>选择一个技能，先核对来源、许可和资源。请勿选择业务资料目录。</p>
      <ul>
        {folderScope && <li><button type="button" disabled={busy} aria-label="选择技能文件夹"
          onClick={() => select(() => inspectTrialSkillFolder(folderScope))}>
          <strong>选择技能文件夹</strong><span>根目录应包含 SKILL.md，连同声明的资源一起核对</span>
        </button></li>}
        <li><button type="button" disabled={busy} aria-label="选择 ZIP 或 SKILL.md"
          onClick={() => { setShowImport(false); input.current?.click(); }}>
          <strong>选择技能文件</strong><span>ZIP 或独立的 SKILL.md，最大 16 MiB</span>
        </button></li>
      </ul>
    </section>}
    {isolated ? <p className="skill-status">隔离介质 · 仅显示本次授权核验通过的企业技能。申请生效后才可选用。</p> : <div className="skill-tabs">
      {(["enterprise", "personal"] as const).map((id) => <button key={id}
        data-testid={"tab-" + id} aria-pressed={tab === id} disabled={busy}
        onClick={() => { setTab(id); setShowImport(false); setShowExamples(false); setReview(null); setError(""); setNotice(""); setRefresh((n) => n + 1); }}>
        {id === "enterprise" ? "企业技能" : "我的技能"}
      </button>)}
      {managed && !offline && tab === "enterprise" && <button className="skill-sync" disabled={busy}
        onClick={() => mutate(syncEnterpriseSkills, "已核对企业目录。新版本需申请生效。")}>同步企业技能</button>}
      <button className="skill-sync" disabled={busy || loading} onClick={() => void perform(async () => {
        setScan(null);
        setScan(await scanHealth());
      })}>{scan ? "重新检查" : "检查扫描器"}</button>
    </div>}
    {scan && <p data-testid="scan-status" role="status" className={scan.ready ? "skill-status" : "skill-warning"}>
      {scan.ready ? "扫描器可用。已隔离的技能需逐个重新核验。" : scan.reason || "扫描器暂不可用，技能仅可隔离待审。"}
      <span title={scan.policy_digest}> {scan.engine} · {new Date(scan.checked_at).toLocaleTimeString("zh-CN")}</span>
    </p>}
    {!managed && tab === "personal" && <section className="skill-samples">
      <button type="button" data-testid="bundled-skills" className="skill-samples-toggle"
        disabled={busy} aria-expanded={showExamples} aria-controls="skill-examples"
        onClick={() => { setShowImport(false); setShowExamples((open) => !open); }}>
        <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor"
          strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="m6 3 5 5-5 5" /></svg>
        试用随包技能
      </button>
      <div id="skill-examples" hidden={!showExamples}>
        {showExamples && <>
          <p>选择样例先查看执行步骤。确认安装并申请生效后，才能在任务中选用。</p>
          <ul>
            {examples.map(({ kind, label, detail }) => <li key={kind}>
              <button type="button" disabled={busy} data-testid={"sample-skill-" + kind}
                onClick={() => select(() => sampleSkillPackage(kind))}>
                <strong>{label}</strong><span>{detail}</span>
              </button>
            </li>)}
          </ul>
        </>}
      </div>
    </section>}
    {error && <div role="alert" data-testid="skills-error" className="skill-warning">
      {error} <button disabled={busy} onClick={() => { setError(""); setRefresh((n) => n + 1); }}>刷新目录</button>
    </div>}
    {notice && <p role="status" className="skill-status">{notice}</p>}
    {review && <section data-testid="skill-review" className="skill-review" aria-label="核对技能">
      <h2>{review.item.name} · {review.current ? "v" + review.current.version + " → " : ""}v{review.item.version}</h2>
      <p>{review.duplicate ? review.duplicate.verdict + "。未重复写入。" + review.duplicate.detail
        : review.item.state === "quarantined" ? review.upload
        ? review.item.reason || "暂时只能隔离待审，不能启用。" : "重新核验通过后才能生效，若失败将继续隔离。"
        : review.upload ? "本机预检通过。安装后仍需申请生效。" : "切换后，新任务将使用所选版本。"}</p>
      <Meta row={review.item} before={review.current} />
      {review.upload && "ticket" in review.upload && !review.duplicate &&
        <p>将在确认时重新核对原文件夹。请在 10 分钟内确认，期间请勿移动或修改文件。</p>}
      <p>只运行列出的本机动作和获准步骤，不执行脚本或访问外网。</p>
      <div className="skill-review-actions">
        <button disabled={busy} onClick={() => setReview(null)}>{review.duplicate ? "关闭" : "取消"}</button>
        {!review.duplicate && <button className="skill-primary" data-testid={review.upload ? "confirm-install" : "confirm-version"}
          disabled={busy} onClick={() => confirm(review)}>
          {review.item.state === "quarantined" ? (review.upload ? "仅保存待审" : "确认重新核验")
            : review.upload ? "确认安装" : review.rollback ? "确认回退" : "确认生效"}
        </button>}
      </div>
    </section>}
    <ul data-testid="skill-list" className="skill-grid">
      {visible.map((versions) => <SkillCard key={versions[0].skill_id} versions={versions} warnings={warnings} busy={busy || loading} scope={folderScope}
        onUse={onUse && ((row) => { if (onUse(row) === false) setRefresh(n => n + 1); })} onReview={setReview} mutate={mutate} />)}
      {!visible.length && !error && !review && !showExamples && <li className="skill-empty">{loading ? "正在读取本机目录…" : needle
        ? "当前分组没有匹配的技能" : isolated ? "没有与介质授权匹配的企业技能，请联系管理员核对。" : tab === "personal"
          ? managed ? "还没有个人技能。可从本地导入技能包。"
            : "还没有个人技能。可试用随包技能，也可从本地导入文件夹、ZIP 或独立的 SKILL.md。"
          : "当前没有可见技能，可从本地导入。"}</li>}
    </ul>
    {tab === "personal" && !isolated && <section className="skill-inventory">
      {!managed && <div>
        <button disabled={busy} onClick={() => void perform(async () => {
          await openTrialSkillRoot("local");
          setNotice("已请求打开我的技能目录。手动放入的文件不会自动生效。");
        })}>打开技能目录</button>
        <p>只打开本机已安装的个人技能目录。请通过“从本地导入”安装或升级。</p>
      </div>}
      <input type="file" hidden multiple ref={inventoryInput} accept=".md,.zip" data-testid="skill-inventory-files"
        onChange={(e) => {
          const files = Array.from(e.currentTarget.files ?? []);
          e.currentTarget.value = "";
          if (files.length) inspectBatch(files);
        }} />
      <button disabled={busy} onClick={() => inventoryInput.current?.click()}>盘点现有技能包</button>
      <p>每次最多选择 30 个包，逐个检查兼容性和依赖。只做预检，不会安装。</p>
      {inventory.length > 0 && <ul data-testid="skill-inventory-results">
        {inventory.map((row, i) => <li key={i}>
          <strong>{row.filename} · {row.verdict}</strong><p>{row.detail}</p>
        </li>)}
      </ul>}
    </section>}
    <footer className="skill-help">
      {tab === "personal" ? "只支持声明式办公技能。ZIP 或 SKILL.md 最大 16 MiB，不自动安装依赖。" :
        isolated ? "仅使用本机规则。需要其他版本时，请联系管理员重新签发隔离介质。" :
        offline ? "已离线，仅可使用切换前已经同步并生效的获准技能。" :
        managed ? "这里只显示当前岗位获准的技能。首次同步后，请核对版本并申请生效。" :
          "当前显示随应用安装的技能。配对企业服务后可同步岗位技能。"}
    </footer>
  </section>;
}
