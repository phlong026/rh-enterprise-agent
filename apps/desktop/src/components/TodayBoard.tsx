// 今日任务看板（图 02 右栏，R07 / T07）：
// 待确认 / 处理中 / 已完成（含失败与取消的历史标记）。
// 推进只走核验事件（advanceTask）；卡片操作单飞防重。
import { useEffect, useRef, useState } from "react";
import { advanceTask, todayBoard, type TaskCard, type TodayBoard as Board } from "../lib/bridge";

const STATUS_LABEL: Record<string, string> = {
  created: "已创建",
  running: "处理中",
  waiting_confirm: "待确认",
  done: "已完成",
  failed: "失败",
  cancelled: "已取消",
};

const NEXT_ACTION: Partial<Record<string, { kind: string; label: string }>> = {
  created: { kind: "task.started", label: "开始" },
  running: { kind: "draft.ready", label: "生成草稿" },
  waiting_confirm: { kind: "task.done", label: "确认完成" },
};

function Section({
  title,
  cards,
  testId,
  onAdvance,
  onPreview,
  busy = false,
}: {
  title: string;
  cards: TaskCard[];
  testId: string;
  onAdvance?: (taskId: string, kind: string) => void;
  onPreview?: (taskId: string) => void;
  busy?: boolean;
}) {
  return (
    <section data-testid={testId} className="w-full">
      <h3 className="text-xs font-medium text-slate-400">
        {title}
        <span className="ml-1">{cards.length}</span>
      </h3>
      <ul className="mt-2 flex flex-col gap-2">
        {cards.map((card) => {
          const action = NEXT_ACTION[card.status];
          return (
            <li
              key={card.task_id}
              data-testid={`card-${card.task_id}`}
              className="flex items-center justify-between rounded-xl border border-slate-100 px-3 py-2 text-sm"
            >
              <span className="text-slate-700">{card.title}</span>
              <span className="flex items-center gap-2">
                <span
                  className={
                    "rounded-full px-2 py-0.5 text-[10px] " +
                    (card.status === "waiting_confirm"
                      ? "bg-amber-100 text-amber-700"
                      : card.status === "done"
                        ? "bg-emerald-100 text-emerald-700"
                        : card.status === "failed" || card.status === "cancelled"
                          ? "bg-slate-200 text-slate-500"
                          : "bg-sky-100 text-sky-700")
                  }
                >
                  {STATUS_LABEL[card.status] ?? card.status}
                </span>
                {action && onAdvance && (
                  <button
                    className="rounded-lg bg-slate-900 px-2 py-1 text-[10px] text-white disabled:opacity-40"
                    disabled={busy}
                    onClick={() => onAdvance(card.task_id, action.kind)}
                  >
                    {action.label}
                  </button>
                )}
                {onPreview && (
                  <button
                    data-testid={`preview-${card.task_id}`}
                    className="rounded-lg border border-slate-200 px-2 py-1 text-[10px] text-slate-600"
                    onClick={() => onPreview(card.task_id)}
                  >
                    预览
                  </button>
                )}
              </span>
            </li>
          );
        })}
        {cards.length === 0 && <li className="text-xs text-slate-300">暂无</li>}
      </ul>
    </section>
  );
}

function TodayBoardView({
  onPreview,
  refreshToken = 0,
}: {
  onPreview?: (taskId: string) => void;
  refreshToken?: number;
}) {
  const [board, setBoard] = useState<Board | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const reqGenRef = useRef(0);

  useEffect(() => {
    const gen = ++reqGenRef.current;
    todayBoard()
      .then((next) => {
        if (gen !== reqGenRef.current) return;
        setError(null);
        setBoard(next);
      })
      .catch((err) => {
        if (gen !== reqGenRef.current) return;
        setError(String(err));
      });
  }, [refreshToken]);

  async function handleAdvance(taskId: string, kind: string) {
    if (busy) return;
    const gen = ++reqGenRef.current;
    setBusy(true);
    setError(null);
    try {
      const next = await advanceTask(taskId, kind);
      if (gen === reqGenRef.current) setBoard(next);
    } catch (err) {
      if (gen === reqGenRef.current) setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  if (error) {
    return (
      <p data-testid="board-error" className="text-sm text-red-500">
        {error}
      </p>
    );
  }
  if (!board) {
    return <p className="text-xs text-slate-300">正在加载今日任务…</p>;
  }

  return (
    <div data-testid="today-board" className="flex w-full flex-col gap-4 pt-10">
      <Section
        title="待确认"
        cards={board.waiting_confirm}
        testId="group-waiting"
        onAdvance={handleAdvance}
        onPreview={onPreview}
        busy={busy}
      />
      <Section title="处理中" cards={board.running} testId="group-running" onAdvance={handleAdvance} onPreview={onPreview} busy={busy} />
      <Section title="已完成" cards={board.done} testId="group-done" />
    </div>
  );
}

export default TodayBoardView;
