import type { Header, JobProgress, Phase } from "../lib/trial";
import "./TaskProgress.css";

// 复核已生成的草稿时，持久化状态仍是 review。仅活跃的复核请求归入处理中。
export function displayPhase(head: Header): Phase {
  if (head.status === "done" && head.fee_pending) return "review";
  return head.status === "review" && head.progress?.phase === "inference" ? "preparing" : head.status;
}

export function activeProgress(head: Header) {
  const p = head.progress;
  if (displayPhase(head) !== "preparing" || !p || !p.label.trim()) return undefined;
  return p;
}

export default function TaskProgress({ progress, compact = false }: { progress: JobProgress; compact?: boolean }) {
  const { completed, total, label, phase } = progress;
  // 没有可核验的计划步数时只展示当前动作，不能用时间、状态或已生成草稿推算进度。
  const counted = phase !== "inference" && Number.isSafeInteger(total) && total > 0
    && Number.isSafeInteger(completed) && completed >= 0 && completed <= total;
  return <span className={"task-progress" + (compact ? " is-compact" : "")}
    role={compact ? undefined : "status"} aria-atomic={compact ? undefined : true}>
    <span className="progress-action">{label}</span>
    {counted && <>
      <span className="progress-count">{!compact && "已完成 "}{completed} / {total} 步</span>
      <progress max={total} value={completed} aria-label="已完成步骤" aria-valuetext={completed + " / " + total + " 步"} />
    </>}
  </span>;
}
