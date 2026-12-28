import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { FormatPreference } from "../lib/trial";
import "./LibraryView.css";

type Props = { project: string; workspace?: string; onUse?: (skillId: string, preference: FormatPreference) => void };
type Source = { doc_id: string; title: string; bytes: number; version: string };
type Hit = Pick<Source, "doc_id" | "title" | "version"> & { snippet: string; citation: string };
type Scope = "project" | "personal";
type MemoryKey = "format" | "note";
type Preference = {
  memory_id: string;
  revision: string;
  scope: Scope | "enterprise";
  key: MemoryKey;
  value: string;
  expires_at: number | null;
  effective: boolean;
  source: string;
};
type Snapshot = {
  project: string;
  access: { library: boolean; memory: boolean; formats: string[] };
  applied_skill: string | null;
  sources: Source[];
  hits: Hit[];
  memories: Preference[];
  invalidated: number;
};
type Confirmation = { mode: "replace" | "forget"; memory: Preference };

const formats = [
  { value: "pptx", label: "周报 · PPTX", kind: "weekly" },
  { value: "xlsx", label: "对账表 · XLSX", kind: "recon" },
  { value: "docx", label: "会议纪要 · DOCX", kind: "minutes" },
];
const scopes = { project: "本项目", personal: "个人通用", enterprise: "企业规则" };
const memoryValue = (item: Preference) => item.key === "format"
  ? formats.find((entry) => entry.value === item.value)?.label ?? item.value
  : item.value;
function Panel({ project, workspace = "local", onUse }: Props) {
  const args = { scope: workspace, project };
  const read = (query: string, useRevision?: string) => invoke<Snapshot>("list_project_library", {
    ...args, query, ...(useRevision ? { useRevision } : {}),
  });
  const [data, setData] = useState<Snapshot | null>(null);
  const [query, setQuery] = useState("");
  const [searched, setSearched] = useState("");
  const [scope, setScope] = useState<Scope>("project");
  const [key, setKey] = useState<MemoryKey>("format");
  const [format, setFormat] = useState("pptx");
  const [note, setNote] = useState("");
  const [days, setDays] = useState("30");
  const [confirmation, setConfirmation] = useState<Confirmation | null>(null);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");
  const active = useRef(true);
  const request = useRef(0);
  const performing = useRef(false);
  const recentSearch = useRef("");

  async function run(
    action: () => Promise<Snapshot | null>,
    success = "",
    term = "",
    applied?: Preference,
  ) {
    if (performing.current) return;
    const token = ++request.current;
    performing.current = true;
    setBusy(true);
    setError("");
    setStatus("");
    setConfirmation(null);
    try {
      const result = await action();
      if (!active.current || token !== request.current || !result) return;
      if (result.project !== project) throw new Error("当前项目已切换，请刷新资料");
      if (!result.access) throw new Error("未取得本工作区权限，请刷新资料。");
      setData(result);
      const currentTerm = result.access.library ? term : "";
      setSearched(currentTerm);
      recentSearch.current = currentTerm;
      if (!currentTerm) setQuery("");
      if (!result.access.memory) setNote("");
      if (result.invalidated) {
        setStatus("原件已变化、移走或不可读，已移除 " + result.invalidated + " 份索引。请重新选择需要使用的资料。");
      } else {
        setStatus(success);
      }
      if (applied && result.access.memory) {
        const current = result.memories.find((m) => m.effective && m.revision === applied.revision && m.key === "format");
        const chosen = formats.find((f) => f.value === current?.value);
        if (!chosen || !result.access.formats.includes(chosen.value)) {
          setStatus("原偏好已失效或发生变化，请重新确认。");
        } else if (result.applied_skill !== (workspace === "local" ? "builtin-" : "s-") + chosen.kind) {
          setStatus(workspace === "local" ? "请先启用对应的内置技能。" : "请先同步并启用获准的企业技能。");
        } else onUse?.(result.applied_skill, { project, revision: applied.revision });
      }
    } catch (err) {
      if (!active.current || token !== request.current) return;
      setError(String(err));
      setData(null);
      setSearched("");
      setQuery("");
      setNote("");
      recentSearch.current = "";
    } finally {
      if (token === request.current) {
        performing.current = false;
        if (active.current) setBusy(false);
      }
    }
  }

  useEffect(() => {
    active.current = true;
    function refresh() {
      const term = recentSearch.current;
      void run(() => read(term), "", term);
    }
    refresh();
    window.addEventListener("focus", refresh);
    return () => {
      active.current = false;
      request.current++;
      performing.current = false;
      window.removeEventListener("focus", refresh);
    };
    // 外层 key 同时包含会话和项目，切换时销毁旧查询、表单及在途响应。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [workspace, project]);

  const choices = formats.filter(f => data?.access.formats.includes(f.value));
  const selectedFormat = choices.find(f => f.value === format)?.value ?? choices[0]?.value;

  function save(expected: string | null) {
    if (key === "format" && !selectedFormat) return;
    const input = { scope, key, value: key === "format" ? selectedFormat : note.trim(), days: days ? Number(days) : null, expected };
    void run(async () => {
      const updated = await invoke<Snapshot>("save_project_memory", { ...args, input });
      if (active.current && key === "note") setNote("");
      return updated;
    }, "已保存" + scopes[scope] + "记忆");
  }

  function confirm(choice: Confirmation) {
    const memory = choice.memory;
    if (choice.mode === "replace") return save(memory.revision);
    void run(() => invoke<Snapshot>("remove_project_memory", {
      ...args, memoryId: memory.memory_id, revision: memory.revision,
    }), "记忆已删除");
  }

  const locked = data?.memories.some((m) => m.key === key && m.scope === "enterprise");
  const available = !busy && data !== null;
  return <section className="project-library" aria-label="项目资料与记忆" aria-busy={busy}>
    <div className="library-head">
      <h2>项目资料</h2>
      <button type="button" disabled={busy} onClick={() => void run(() => read(searched), "", searched)}>刷新资料</button>
      {data?.access.library && <button className="library-primary" disabled={!available} onClick={() =>
        void run(() => invoke<Snapshot | null>("index_library_file", args), "资料已加入本项目索引")}>选择文件并索引</button>}
    </div>
    {data && !data.access.library && !data.access.memory && <p className="library-hint">当前岗位未开放项目资料或记忆。</p>}
    {data?.access.library && <p className="library-hint">仅索引你选择的 UTF-8 文本、Markdown 或 CSV，每份最多 2 MiB。正文和原件位置保存在本机，检索时会重新核对原件。</p>}
    {error && <p className="library-error" role="alert">{error}</p>}
    {status && <p className="library-status" role="status">{status}</p>}
    {busy && !data && <p role="status">正在核对本机资料…</p>}
    {data?.access.library && <>
      <form className="library-search" onSubmit={(e) => {
        e.preventDefault();
        const term = query.trim();
        void run(() => read(term), "", term);
      }}>
        <input type="search" aria-label="资料关键词" value={query} maxLength={200} placeholder="搜索本项目的文件名或正文"
          disabled={busy} onChange={(e) => setQuery(e.currentTarget.value)} />
        <button disabled={!available || !query.trim()}>检索</button>
      </form>
      {searched && <div className="library-results" aria-live="polite">
        <h3>“{searched}”的检索结果 · {data.hits.length} 份</h3>
        {data.hits.map((hit) => <blockquote key={hit.doc_id}>
          <p>{hit.snippet}</p>
          <cite title={hit.citation}>{hit.title} · 第 {hit.citation.split("#L").pop()} 行 · {hit.version.slice(7, 19)}</cite>
        </blockquote>)}
      </div>}
      {!data.sources.length && <p className="library-hint">本项目尚未索引资料。</p>}
      <ul className="library-list">
        {data.sources.map((item) => <li key={item.doc_id}>
          <div><strong>{item.title}</strong>
            <p title={item.version}>{item.bytes.toLocaleString("zh-CN")} 字节 · {item.version.slice(7, 19)}</p>
          </div>
          <button disabled={busy} aria-label={"撤销索引 " + item.title} title="删除本机索引并保留原件"
            onClick={() => void run(() => invoke<Snapshot>("remove_library_source", {
              ...args, docId: item.doc_id, version: item.version,
            }), "已撤销索引，原件保留")}>撤销索引</button>
        </li>)}
      </ul>
    </>}
    {data?.access.memory && <section className="library-prefs" aria-label="显式记忆">
        <h2>记忆与偏好</h2>
        <p className="library-hint">只保留你主动保存的偏好。项目偏好优先于个人通用值，企业规则优先。备注仅供本机查阅。</p>
        <ul className="library-list">
          {data.memories.map((m) => <li key={m.memory_id}>
            <div><strong>{memoryValue(m)}</strong>
              <p><span>{scopes[m.scope]}</span> · <span>{m.source}</span> · {m.expires_at
                ? new Date(m.expires_at).toLocaleDateString("zh-CN") + " 到期" : "长期"}
                {!m.effective && " · 已被覆盖"}</p>
            </div>
            <div className="library-actions">
              {onUse && m.effective && m.key === "format" && (data.access.formats.includes(m.value)
                ? <button disabled={busy} onClick={() => void run(() => read(searched, m.revision), "", searched, m)}>按偏好新建</button>
                : <span className="library-hint">当前岗位未授权此格式</span>)}
              {m.scope !== "enterprise" && <button disabled={busy}
                onClick={() => setConfirmation({ mode: "forget", memory: m })}>删除记忆</button>}
            </div>
          </li>)}
        </ul>
        <form onSubmit={(e) => {
          e.preventDefault();
          const previous = data.memories.find((m) => m.key === key && m.scope === scope);
          if (previous) setConfirmation({ mode: "replace", memory: previous });
          else save(null);
        }}>
          <fieldset className="library-controls" disabled={busy} onChange={() => setConfirmation(null)}>
            <label>范围<select value={scope} onChange={(e) => setScope(e.currentTarget.value as Scope)}>
              <option value="project">本项目</option><option value="personal">个人通用</option>
            </select></label>
            <label>记忆类型<select value={key} onChange={(e) => setKey(e.currentTarget.value as MemoryKey)}>
              <option value="format">成果格式</option><option value="note">备注</option>
            </select></label>
            {key === "format" ? <label>默认格式<select aria-label="默认格式" disabled={!selectedFormat}
              value={selectedFormat ?? ""} onChange={(e) => setFormat(e.currentTarget.value)}>
              {!selectedFormat && <option value="">暂无获准格式</option>}
              {choices.map((entry) => <option key={entry.value} value={entry.value}>{entry.label}</option>)}
            </select></label> : <label className="library-note">备注内容
              <input aria-label="备注内容" value={note} onChange={(e) => setNote(e.currentTarget.value)} maxLength={300} placeholder="填写本机查阅的单行备注" />
            </label>}
            <label>有效期<select value={days} onChange={(e) => setDays(e.currentTarget.value)}>
              {["1", "7", "30", "90", ""].map((v) => <option key={v} value={v}>{v ? v + " 天" : "长期"}</option>)}
            </select></label>
            <button className="library-primary" disabled={locked || (key === "note" ? !note.trim() : !selectedFormat)}>保存记忆</button>
          </fieldset>
        </form>
        {locked && <p className="library-hint">当前偏好由企业规则指定，无法编辑。</p>}
        {confirmation && <div className="library-confirm">
          <p>{confirmation.mode === "replace" ? "确认覆盖" : "确认删除"}{scopes[confirmation.memory.scope]}记忆“{memoryValue(confirmation.memory)}”？</p>
          <button disabled={busy} onClick={() => setConfirmation(null)}>取消</button>
          <button className="library-primary" disabled={busy} onClick={() => confirm(confirmation)}>
            {confirmation.mode === "replace" ? "确认覆盖" : "确认删除"}
          </button>
        </div>}
      </section>}
  </section>;
}

export default function LibraryView(props: Props) {
  return <Panel key={JSON.stringify([props.workspace, props.project])} {...props} />;
}
