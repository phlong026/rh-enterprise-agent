import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import "./ScheduleView.css";

const tools = [
  { id: "task_status", title: "任务状态", detail: "按待复核、已完成、已取消和其他状态统计数量。" },
  { id: "recent_drafts", title: "关联草稿数", detail: "统计近 7 天更新的任务所关联的全部草稿版本数。" },
] as const;
type Tool = typeof tools[number]["id"];
type Grant = { tool: Tool; until: string };
type Job = { id: number; tool: Tool; slot: string; next: string; enabled: boolean };
type Receipt = {
  id: number;
  tool: Tool | "blocked";
  at: string;
  due?: string;
  state: "done" | "denied" | "failed" | "missed" | "expired";
  source: "timer" | "manual";
  detail: string;
};
type State = { available: Tool[]; grants: Grant[]; jobs: Job[]; history: Receipt[] };
const stateNames = { done: "已完成", missed: "已错过", denied: "已拒绝", failed: "未完成", expired: "需授权" };
const title = (id: Receipt["tool"]) => tools.find(t => t.id === id)?.title ?? "未开放的工具";

type Props = { managed?: boolean; scope?: string; offline?: boolean };

export default function ScheduleView({ managed = false, scope = "local", offline = false }: Props) {
  const enterpriseScope = scope !== "local";
  if (offline || !scope || managed !== enterpriseScope) {
    return <section className="schedule-page">
      <h1>定时计划</h1>
      <p className="sch-notice">{offline ? "离线时暂停企业计划。恢复在线配对后可查看和授权。" : "企业会话已变更，请重新配对。"}</p>
    </section>;
  }
  return <WorkspaceSchedules key={scope} scope={scope} managed={managed} />;
}

function WorkspaceSchedules({ managed, scope }: { managed: boolean; scope: string }) {
  const [snapshot, setSnapshot] = useState<State | null>(null);
  const [slot, setSlot] = useState("09:00");
  const [selection, setSelection] = useState<Tool>("task_status");
  const [confirmId, setConfirmId] = useState<number | null>(null);
  const [waiting, setWaiting] = useState(false);
  const [error, setError] = useState("");
  const [pendingOnly, setPendingOnly] = useState(false);
  const [message, setMessage] = useState("");
  const sequence = useRef(0);
  const inFlight = useRef(false);
  const refresh = useCallback(async (
    command = "schedule_state", args?: Record<string, unknown>, silent = false,
  ) => {
    if (inFlight.current) return;
    const current = ++sequence.current;
    inFlight.current = true;
    setWaiting(true);
    if (!silent) { setError(""); setMessage(""); }
    try {
      const next = await invoke<State>(command, { ...args, scope });
      if (sequence.current !== current) return;
      setError("");
      if (managed && command === "schedule_state") setMessage("");
      setSnapshot(next);
      if (command !== "schedule_state") {
        setConfirmId(null);
        if (command === "schedule_probe") {
          setPendingOnly(false);
          setMessage(next.history[0]?.detail ?? "已更新统计记录。");
        } else {
          setMessage(command === "schedule_grant" ? "工具授权已更新。" : "计划已更新。");
        }
      }
    } catch (reason) {
      if (sequence.current !== current) return;
      const text = typeof reason === "string" ? reason : "请在已安装的桌面应用内打开定时计划。";
      if (managed || command === "schedule_state") {
        setSnapshot(null);
        setConfirmId(null);
      }
      setMessage("");
      setError(text);
    } finally {
      if (sequence.current === current) {
        inFlight.current = false;
        setWaiting(false);
      }
    }
  }, [managed, scope]);

  useEffect(() => {
    void refresh();
    return () => {
      sequence.current++;
      inFlight.current = false;
    };
  }, [refresh]);

  const needsRefresh = !managed || !!snapshot?.available?.length;
  useEffect(() => {
    if (!needsRefresh) return;
    const visibleRefresh = () => {
      if (!document.hidden) void refresh("schedule_state", undefined, true);
    };
    const timer = window.setInterval(visibleRefresh, managed ? 60_000 : 20_000);
    document.addEventListener("visibilitychange", visibleRefresh);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", visibleRefresh);
    };
  }, [refresh, managed, needsRefresh]);

  const available = tools.filter(t => !managed || snapshot?.available?.includes(t.id));
  const grants = snapshot?.grants.filter(g => available.some(t => t.id === g.tool)) ?? [];
  const authorized = (tool: Tool) => grants.find(g => g.tool === tool);
  const chosen = authorized(selection) ? selection : grants[0]?.tool;
  const nextRun = (job: Job) => {
    const grant = authorized(job.tool);
    if (!job.enabled) return <p>已暂停</p>;
    if (!grant) return <p>等待工具授权</p>;
    if (managed && grant.until < job.next) {
      return <p>下次计划 <time>{job.next}</time>，需在计划时间前重新配对并授权。</p>;
    }
    return <p>下次运行 <time>{job.next}</time></p>;
  };
  const update = (id: number, action: string) => void refresh("schedule_update", { id, action });
  const visible = snapshot?.history.filter(row => !pendingOnly || row.state !== "done") ?? [];

  return <section className="schedule-page" aria-labelledby="schedule-heading">
    <header className="sch-header">
      <div>
        <h1 id="schedule-heading">定时计划</h1>
        <p>按电脑本地时间每日运行。应用退出或休眠时错过的任务不补跑。</p>
      </div>
      <button type="button" disabled={waiting} onClick={() => void refresh()}>刷新</button>
    </header>
    {error && <div role="alert" className="sch-notice sch-bad">{error}</div>}
    {message && <div role="status" className="sch-notice">{message}</div>}
    {waiting && !snapshot && <p role="status">正在读取当前工作区的计划…</p>}
    {snapshot && !available.length && <p className="sch-notice">管理员尚未开放本岗位的只读统计工具。请联系管理员核对岗位权限。</p>}
    {snapshot && available.length > 0 && <>
      <section className="sch-pane">
        <h2>{managed ? "企业工作区只读工具" : "本机只读工具"}</h2>
        <p>{managed ? "仅统计当前账号在本机的任务。工具需管理员开放，授权只在本次在线配对内有效，重新配对后需再次授权。" : "每项工具可单独授权 30 天，随时撤销。"}内置 MCP 连接器仅查看数量，不读取正文、上传文件或调用模型。</p>
        {available.map(tool => {
          const grant = authorized(tool.id);
          return <div className="sch-line" key={tool.id}>
            <div className="sch-info">
              <h3>{tool.title}</h3><p>{tool.detail}</p>
              <small>{grant ? "授权至 " + grant.until : "尚未授权或已过期"}</small>
            </div>
            <div className="sch-actions">
              <button type="button" disabled={!grant || waiting} aria-label={"查看" + tool.title}
                onClick={() => void refresh("schedule_probe", { tool: tool.id })}>立即查看</button>
              <button type="button" className={grant ? "sch-secondary" : "sch-primary"}
                aria-label={grant ? "撤销" + tool.title + "授权" : managed ? "本次配对授权" + tool.title : "授权" + tool.title + " 30 天"} disabled={waiting}
                onClick={() => void refresh("schedule_grant", { tool: tool.id, enabled: !grant })}>
                {grant ? "撤销授权" : managed ? "本次配对授权" : "授权 30 天"}
              </button>
            </div>
          </div>;
        })}
      </section>
      <section className="sch-pane">
        <h2>我的计划</h2>
        <form className="sch-form" onSubmit={event => {
          event.preventDefault();
          if (chosen) void refresh("schedule_create", { tool: chosen, slot });
        }}>
          <label>统计项目
            <select value={chosen ?? ""} disabled={!chosen || waiting} onChange={e => setSelection(e.target.value as Tool)}>
              {!chosen && <option value="">请先授权一项工具</option>}
              {tools.filter(t => authorized(t.id)).map(t => <option key={t.id} value={t.id}>{t.title}</option>)}
            </select>
          </label>
          <label>每日时间
            <input type="time" value={slot} required disabled={waiting} onChange={e => setSlot(e.target.value)}/>
          </label>
          <button type="submit" className="sch-primary" disabled={!chosen || waiting || !slot}>添加计划</button>
        </form>
        {!snapshot.jobs.length && <p className="sch-empty">暂无计划。授权工具后可先查看统计，再选择每天的运行时间。</p>}
        {snapshot.jobs.map(job => <div key={job.id} className="sch-line">
          <div className="sch-info">
            <h3>{title(job.tool)} · 每天 {job.slot}</h3>
            {nextRun(job)}
            <small>{managed ? "当前企业账号在本机配置" : "来源为本机手动配置"}</small>
          </div>
          <div className="sch-actions">
            {confirmId === job.id ? <>
              <span>保留运行记录，确认删除计划？</span>
              <button type="button" disabled={waiting} onClick={() => setConfirmId(null)}>取消</button>
              <button type="button" className="sch-danger" disabled={waiting} onClick={() => update(job.id, "delete")}>确认删除</button>
            </> : <>
              <button type="button" disabled={waiting || (!job.enabled && !authorized(job.tool))}
                onClick={() => update(job.id, job.enabled ? "pause" : "resume")}>{job.enabled ? "暂停" : "恢复"}</button>
              <button type="button" className="sch-danger" disabled={waiting} onClick={() => setConfirmId(job.id)}>删除</button>
            </>}
          </div>
        </div>)}
      </section>
      <section className="sch-pane">
        <div className="sch-header">
          <h2>运行记录 <small>最近 50 条</small></h2>
          <label className="sch-filter"><input type="checkbox" checked={pendingOnly}
            onChange={e => setPendingOnly(e.target.checked)}/>仅看待处理</label>
        </div>
        {!visible.length && <p className="sch-empty">{pendingOnly ? "暂无待处理记录。" : "首次执行后会显示统计结果和来源。"}</p>}
        <ol>
          {visible.map(row => <li className="sch-entry" key={row.id}>
            <div className="sch-info">
              <h3>{title(row.tool)} <span className={row.state === "done" ? "sch-success" : "sch-warn"}>{stateNames[row.state]}</span></h3>
              <p>{row.detail}</p>
              {row.due && row.due !== row.at && <small>原定时间 {row.due}</small>}
            </div>
            <div className="sch-when"><time>{row.at}</time><small>{row.source === "timer" ? "每日计划" : "手动查看"}</small></div>
          </li>)}
        </ol>
      </section>
    </>}
  </section>;
}
