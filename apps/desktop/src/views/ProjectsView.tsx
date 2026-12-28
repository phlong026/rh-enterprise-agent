import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import LibraryView from "./LibraryView";
import { listProjects, projectLabel, TaskResults, type Project, type ProjectProps } from "./SearchView";
import "./ProjectSearch.css";

function ProjectsPanel({ scope, onOpen, onNew }: ProjectProps) {
  const [projects, setProjects] = useState<Project[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState("");
  const [retry, setRetry] = useState(0);
  const request = useRef(0);

  useEffect(() => {
    const token = ++request.current;
    setBusy(true);
    setError("");
    listProjects(scope).then((rows) => {
      if (request.current !== token) return;
      setProjects(rows);
      setSelected((prior) => rows.some((p) => p.name === prior) ? prior : rows[0]?.name ?? null);
    }).catch((err) => {
      if (request.current !== token) return;
      setError(String(err));
      setProjects([]);
      setSelected(null);
    }).finally(() => { if (request.current === token) setBusy(false); });
    return () => { request.current++; };
  }, [scope, retry]);

  async function create() {
    const title = name.trim();
    if (busy || !title) return;
    const token = ++request.current;
    setBusy(true);
    setError("");
    try {
      const rows = await invoke<Project[]>("create_trial_project", { scope, name: title });
      if (request.current !== token) return;
      setProjects(rows);
      setSelected(title);
      setName("");
      setCreating(false);
    } catch (err) {
      if (request.current === token) setError(String(err));
    } finally {
      if (request.current === token) setBusy(false);
    }
  }

  return <section className="project-search ps-projects" aria-label="项目工作区">
    <div className="ps-head">
      <h1 data-testid="view-title">项目</h1>
      <button className="ps-action" aria-label="新建项目" disabled={busy || creating} onClick={() => { setCreating(true); setError(""); }}>新建项目</button>
    </div>
    {creating && <form className="ps-create" onSubmit={(e) => { e.preventDefault(); void create(); }}>
      <input aria-label="项目名称" placeholder="输入项目名称" value={name} maxLength={80} autoFocus
        onChange={(e) => setName(e.currentTarget.value)}
        onKeyDown={(e) => { if (e.key === "Enter" && e.nativeEvent.isComposing) e.preventDefault(); }}
        disabled={busy} />
      <button type="submit" className="ps-primary" disabled={busy || !name.trim()}>确认创建</button>
      <button type="button" disabled={busy} onClick={() => { setCreating(false); setError(""); setName(""); }}>取消</button>
    </form>}
    {error && <p role="alert" className="ps-error">{error}
      {!creating && <button onClick={() => setRetry((n) => n + 1)}>重新加载</button>}
    </p>}
    {!projects.length && !error && <p className="ps-empty" role="status">{busy
      ? "正在读取项目…" : "还没有项目。新建项目，或在新任务中填写项目名称。"}</p>}
    {projects.length > 0 && <nav className="ps-picker" aria-label="选择项目">
      {projects.map((p) => <button key={p.name} aria-pressed={selected === p.name} disabled={busy}
        onClick={() => setSelected(p.name)}>
        <span>{projectLabel(p.name)}</span><small>{p.tasks}</small>
      </button>)}
    </nav>}
    {selected !== null && <section className="ps-detail" key={selected}>
      <div className="ps-head">
        <h2>{projectLabel(selected)}</h2>
        <button className="ps-primary" onClick={() => onNew(selected)}>新建任务</button>
      </div>
      <TaskResults scope={scope} query="" project={selected} onOpen={onOpen} inProject />
      {selected !== "" && <LibraryView workspace={scope} project={selected} onUse={(id, preference) => onNew(selected, id, preference)} />}
    </section>}
  </section>;
}

export default function ProjectsView(props: ProjectProps) {
  return <ProjectsPanel key={props.scope} {...props} />;
}
