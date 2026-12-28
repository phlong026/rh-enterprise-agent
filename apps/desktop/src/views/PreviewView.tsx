// 文件预览（图 04 骨架，R09 / T09）：
// 每页请求绑定任务/工件/版本/页码与请求号；文件被替换后旧页拒收、定稿阻断。
import { useCallback, useEffect, useRef, useState } from "react";
import {
  finalizePreview,
  previewPage,
  replaceSampleFile,
  type RenderedPage,
} from "../lib/bridge";

interface PreviewViewProps {
  taskId: string;
  onBack: () => void;
}

function PreviewView({ taskId, onBack }: PreviewViewProps) {
  const [page, setPage] = useState(1);
  const [rendered, setRendered] = useState<RenderedPage | null>(null);
  const [stale, setStale] = useState<string | null>(null);
  const [receipt, setReceipt] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // 活跃请求编号：只采纳最新翻页响应，防止乱序覆盖与 busy 提前解除（修复 PR#11 P2）
  const activeReqRef = useRef(0);

  const load = useCallback(
    async (p: number) => {
      const reqId = ++activeReqRef.current;
      setBusy(true);
      setError(null);
      try {
        const res = await previewPage(taskId, p);
        if (reqId !== activeReqRef.current) return;
        setRendered(res);
      } catch (err) {
        if (reqId !== activeReqRef.current) return;
        setError(String(err));
      } finally {
        if (reqId === activeReqRef.current) setBusy(false);
      }
    },
    [taskId],
  );

  useEffect(() => {
    setPage(1);
    setRendered(null);
    setStale(null);
    setReceipt(null);
    void load(1);
  }, [load]);

  function go(delta: number) {
    const next = page + delta;
    if (!rendered || next < 1 || next > rendered.total_pages) return;
    setPage(next);
    setReceipt(null);
    void load(next);
  }

  // 文件被替换：作废在途预览请求，清空当前渲染，阻断定稿（AC09B）
  async function simulateReplace() {
    activeReqRef.current += 1;
    setBusy(true);
    try {
      await replaceSampleFile();
      setRendered(null);
      setReceipt(null);
      setStale("文件已被替换，当前预览失效，请重新打开");
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function confirmFinalize() {
    if (!rendered) return;
    setBusy(true);
    setError(null);
    try {
      setReceipt(await finalizePreview(rendered.revision));
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex w-full max-w-2xl flex-col items-center pt-12">
      <button
        data-testid="preview-back"
        className="self-start text-sm text-slate-500 hover:text-slate-700"
        onClick={onBack}
      >
        ← 返回
      </button>

      <div className="mt-3 flex w-full items-center justify-between">
        <h1 data-testid="view-title" className="text-xl font-semibold">
          项目周报预览
        </h1>
        {rendered && (
          <span data-testid="revision-badge" className="text-xs text-slate-400">
            版本 v{rendered.revision} · 任务 {rendered.task_id}
          </span>
        )}
      </div>

      {stale && (
        <p data-testid="stale-banner" className="mt-3 w-full rounded-xl bg-amber-50 px-4 py-2 text-sm text-amber-700">
          {stale}
        </p>
      )}
      {error && (
        <p data-testid="preview-error" className="mt-3 w-full rounded-xl bg-red-50 px-4 py-2 text-sm text-red-600">
          {error}
        </p>
      )}
      {receipt && (
        <p data-testid="finalize-receipt" className="mt-3 text-sm text-emerald-600">
          {receipt}
        </p>
      )}

      <div
        data-testid="preview-content"
        className="mt-4 flex min-h-64 w-full items-center justify-center rounded-2xl border border-slate-200 bg-slate-50/60 px-8 text-center text-sm text-slate-600"
      >
        {rendered ? rendered.content : busy ? "加载中…" : stale ?? "无内容"}
      </div>

      <div className="mt-3 flex w-full items-center justify-between text-sm text-slate-500">
        <button
          data-testid="page-prev"
          disabled={!rendered || page <= 1}
          onClick={() => go(-1)}
          className="rounded-lg border border-slate-200 px-3 py-1 disabled:opacity-30"
        >
          ‹
        </button>
        <span data-testid="page-indicator">
          {rendered ? `${rendered.page} / ${rendered.total_pages}` : "–"}
        </span>
        <button
          data-testid="page-next"
          disabled={!rendered || (rendered ? page >= rendered.total_pages : false)}
          onClick={() => go(1)}
          className="rounded-lg border border-slate-200 px-3 py-1 disabled:opacity-30"
        >
          ›
        </button>
      </div>

      <div className="mt-4 flex gap-3">
        <button
          data-testid="simulate-replace"
          className="rounded-xl border border-slate-200 px-3 py-1.5 text-xs text-slate-500 disabled:opacity-40"
          disabled={busy}
          title="演示：文件被替换，旧预览失效（AC09B）"
          onClick={() => void simulateReplace()}
        >
          模拟文件替换
        </button>
        <button
          data-testid="finalize"
          className="rounded-xl bg-slate-900 px-4 py-1.5 text-sm text-white disabled:opacity-40"
          disabled={busy || !rendered}
          onClick={() => void confirmFinalize()}
        >
          确认定稿
        </button>
      </div>
    </div>
  );
}

export default PreviewView;
