import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { phases, timeText, type Phase } from "../lib/trial";
import "./ProjectSearch.css";

export type ProjectProps = {
  scope: string;
  onOpen: (id: string) => void;
  onNew: (project: string, skillId?: string, preference?: import("../lib/trial").FormatPreference) => void;
};

export type Project = { name: string; tasks: number; updated_at: number };
type Hit = {
  id: string;
  title: string;
  project: string;
  skill_name: string;
  status: Phase;
  fee_pending?: boolean;
  updated_at: number;
  file_names: string[];
};
type Results = { hits: Hit[]; notice: string | null; next_offset: number | null };
type Request = { query: string; project: string | null };
type ResultsProps = Pick<ProjectProps, "scope" | "onOpen"> & Request & { inProject?: boolean };

export const listProjects = (scope: string) => invoke<Project[]>("list_trial_projects", { scope });
export const projectLabel = (name: string) => name || "未归档";
// 手动创建和任务录入均不允许控制字符。未归档值与项目名不会冲突。
const UNFILED = "\u0001";

export function TaskResults({ scope, onOpen, query, project, inProject }: ResultsProps) {
  const [results, setResults] = useState<Results | null>(null);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  const request = useRef(0);

  async function load(offset = 0) {
    const token = ++request.current;
    setLoading(true);
    setError("");
    if (offset === 0) setResults(null);
    try {
      const response = await invoke<Results>("search_trial_jobs", { scope, query, project, offset });
      if (request.current !== token) return;
      setResults((old) => {
        if (!old || offset === 0) return response;
        const hits = new Map(old.hits.map((row) => [row.id, row]));
        for (const row of response.hits) hits.set(row.id, row);
        return { ...response, hits: Array.from(hits.values()), notice: response.notice ?? old.notice };
      });
    } catch (err) {
      if (request.current !== token) return;
      setError(String(err));
      setResults(null);
    } finally {
      if (request.current === token) setLoading(false);
    }
  }

  useEffect(() => {
    void load();
    return () => { request.current++; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scope, query, project]);

  if (error) return <div data-testid="search-error" role="alert" className="ps-error">
    {error} <button onClick={() => void load()}>重试</button>
  </div>;
  return <div className="ps-results" aria-busy={loading}>
    {results?.notice && <p data-testid="search-notice" className="ps-notice" role="status">{results.notice}</p>}
    <ul data-testid="search-results">
      {results?.hits.map((hit) => <li key={hit.id} data-testid="search-hit">
        <button onClick={() => onOpen(hit.id)}>
          <span className="ps-task">
            <strong>{hit.title}</strong>
            <span className="ps-meta">
              {!inProject && <span>{projectLabel(hit.project)}</span>}
              {hit.skill_name && <span>{hit.skill_name}</span>}
              <time dateTime={new Date(hit.updated_at).toISOString()}>{timeText(hit.updated_at)}</time>
            </span>
            {hit.file_names.length > 0 && <span className="ps-files">{hit.file_names.join("、")}</span>}
          </span>
          <span className={"ps-phase is-" + (hit.fee_pending?"review":hit.status)}>{hit.fee_pending?"费用待核对":phases[hit.status] ?? "待核对"}</span>
          <svg viewBox="0 0 20 20" fill="none" stroke="currentColor" width="16" height="16" aria-hidden="true">
            <path d="m7 4 6 6-6 6" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </button>
      </li>)}
    </ul>
    {loading ? <p className="ps-empty" role="status">正在读取任务…</p> :
      results && !results.hits.length && !results.notice && <p className="ps-empty">
        {inProject ? "此项目还没有任务。" : "没有匹配的任务或获准文件。"}
      </p>}
    {results?.next_offset != null && <button className="ps-more" disabled={loading}
      onClick={() => void load(results.next_offset ?? 0)}>加载更多</button>}
  </div>;
}

function SearchPanel({ scope, onOpen, onNew }: ProjectProps) {
  const [query, setQuery] = useState("");
  const [project, setProject] = useState<string | null>(null);
  const [projects, setProjects] = useState<Project[]>([]);
  const [error, setError] = useState("");
  const [reload, setReload] = useState(0);
  const [request, setRequest] = useState<(Request & { id: number }) | null>(null);
  const generation = useRef(0);
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    let live = true;
    setError("");
    listProjects(scope).then((rows) => { if (live) setProjects(rows); })
      .catch((err) => { if (live) setError(String(err)); });
    return () => { live = false; };
  }, [scope, reload]);

  function submit(selection: string | null) {
    setRequest({ query: query.trim(), project: selection, id: ++generation.current });
  }

  return <section className="project-search ps-search" aria-label="任务搜索">
    <div className="ps-head">
      <h1 data-testid="view-title">搜索</h1>
      <button className="ps-action" aria-label="新建任务" onClick={() => onNew(project ?? "")}>新建任务</button>
    </div>
    <form className="ps-searchbar" onSubmit={(e) => { e.preventDefault(); submit(project); }}>
      <label className="ps-input">
        <svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true">
          <circle cx="10" cy="10" r="7" /><path d="m15 15 6 6" strokeLinecap="round" />
        </svg>
        <input type="search" ref={input} data-testid="search-input" aria-label="搜索任务与获准文件"
          placeholder="搜索任务标题或获准的文件名" value={query} maxLength={200}
          onChange={(e) => { setQuery(e.currentTarget.value); setRequest(null); }}
          onKeyDown={(e) => { if (e.key === "Enter" && e.nativeEvent.isComposing) e.preventDefault(); }} />
      </label>
      <select data-testid="project-filter" aria-label="项目过滤" value={project === "" ? UNFILED : project ?? ""}
        onChange={(e) => {
          const raw = e.currentTarget.value;
          const value = raw === UNFILED ? "" : raw || null;
          setProject(value);
          submit(value);
        }}>
        <option value="">全部项目</option>
        {projects.map((p) => <option key={p.name} value={p.name || UNFILED}>{projectLabel(p.name)}</option>)}
      </select>
      <button type="submit" className="ps-primary" data-testid="search-run">搜索</button>
      <button type="button" data-testid="search-clear" onClick={() => {
        setRequest(null);
        setQuery("");
        setProject(null);
        input.current?.focus();
      }}>清除选择</button>
    </form>
    {error && <p className="ps-error" role="alert">{error} <button onClick={() => setReload((n) => n + 1)}>重试</button></p>}
    {request ? <TaskResults key={request.id} scope={scope} onOpen={onOpen} query={request.query} project={request.project} />
      : <p className="ps-empty">输入关键词，或选择项目查看相关任务。搜索文件名时会在本机核对原件。</p>}
  </section>;
}

export default function SearchView(props: ProjectProps) {
  return <SearchPanel key={props.scope} {...props} />;
}
