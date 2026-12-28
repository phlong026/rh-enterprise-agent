// 仅保留早期样例实验室的离线回归测试，正式工作台不挂载此组件。
// 项目与核验工作台（接入 T02 子进程探测 + T24 真实表格解析 + T25 收款差异对账）。
import { useEffect, useState } from "react";
import {
  exportOfficeArtifact,
  listRealSamples,
  parseRealSample,
  reconcileRealSample,
  sidecarProbe,
  type ExportedArtifact,
  type ParsedTable,
  type ReconResult,
  type SidecarProbeResult,
} from "../lib/bridge";

const STATUS_LABEL: Record<string, string> = {
  matched: "一致",
  amount_diff: "金额差异",
  flow_only: "仅流水",
  ledger_only: "仅台账",
  needs_review: "待复核",
};

function yuan(cents: number): string {
  const sign = cents < 0 ? "-" : "";
  const abs = Math.abs(cents);
  return `${sign}${(abs / 100).toFixed(2)} 元`;
}

function LegacySampleLab() {
  const [samples, setSamples] = useState<string[]>([]);
  const [probe, setProbe] = useState<SidecarProbeResult | null>(null);
  const [probeError, setProbeError] = useState<string | null>(null);
  const [parsed, setParsed] = useState<ParsedTable | null>(null);
  const [parseError, setParseError] = useState<string | null>(null);
  const [recon, setRecon] = useState<ReconResult | null>(null);
  const [reconCase, setReconCase] = useState<"A" | "B" | null>(null);
  const [reconError, setReconError] = useState<string | null>(null);
  const [exported, setExported] = useState<ExportedArtifact | null>(null);
  const [exportError, setExportError] = useState<string | null>(null);

  useEffect(() => {
    listRealSamples()
      .then(setSamples)
      .catch(() => setSamples([]));
  }, []);

  async function runProbe(role: "pi" | "office", modelEnabled: boolean) {
    setProbeError(null);
    setProbe(null);
    try {
      setProbe(await sidecarProbe(role, modelEnabled));
    } catch (err) {
      setProbeError(String(err));
    }
  }

  async function runParse(name: string) {
    setParseError(null);
    setParsed(null);
    try {
      setParsed(await parseRealSample(name));
    } catch (err) {
      setParseError(String(err));
    }
  }

  async function runRecon(caseId: "A" | "B") {
    setReconError(null);
    setRecon(null);
    setReconCase(caseId);
    try {
      setRecon(await reconcileRealSample(caseId));
    } catch (err) {
      setReconError(String(err));
    }
  }

  async function runExport(kind: "recon_a" | "recon_b" | "weekly_c" | "minutes_d") {
    setExportError(null);
    setExported(null);
    try {
      setExported(await exportOfficeArtifact(kind));
    } catch (err) {
      setExportError(String(err));
    }
  }

  return (
    <div className="flex w-full max-w-3xl flex-col items-start gap-6 py-10">
      <h1 data-testid="view-title" className="text-2xl font-semibold">
        项目
      </h1>

      <section className="w-full rounded-2xl border border-slate-200 p-4">
        <h2 className="text-sm font-medium text-slate-800">T02 受限子进程宿主自检</h2>
        <div className="mt-3 flex flex-wrap gap-2">
          <button
            data-testid="probe-pi-off"
            className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-600"
            onClick={() => void runProbe("pi", false)}
          >
            Pi 探测（关模型）
          </button>
          <button
            data-testid="probe-pi-on"
            className="rounded-lg bg-slate-900 px-3 py-1.5 text-xs text-white"
            onClick={() => void runProbe("pi", true)}
          >
            Pi 探测（开模型）
          </button>
          <button
            data-testid="probe-office"
            className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-700"
            onClick={() => void runProbe("office", false)}
          >
            Office 探测（读表头）
          </button>
        </div>
        {probeError && (
          <p data-testid="probe-error" className="mt-2 text-xs text-amber-700">
            {probeError}
          </p>
        )}
        {probe && (
          <p data-testid="probe-result" className="mt-2 text-xs text-emerald-700">
            角色 {probe.role} · 退出码 {String(probe.exit_code)} · 工具 {probe.tool_called} · 允许列表{" "}
            {probe.allowed_tools.join(", ")}
          </p>
        )}
      </section>

      <section className="w-full rounded-2xl border border-slate-200 p-4">
        <h2 className="text-sm font-medium text-slate-800">T24 本机表格解析（真实读取 samples/）</h2>
        <div className="mt-3 flex flex-wrap gap-2">
          {samples.map((name) => (
            <button
              key={name}
              data-testid={`parse-${name}`}
              className="rounded-lg border border-slate-200 px-2.5 py-1 text-xs text-slate-600 hover:bg-slate-50"
              onClick={() => void runParse(name)}
            >
              {name}
            </button>
          ))}
        </div>
        {parseError && (
          <p data-testid="parse-error" className="mt-2 text-xs text-red-600">
            {parseError}
          </p>
        )}
        {parsed && (
          <div data-testid="parse-result" className="mt-2 text-xs text-slate-700">
            <p>
              表 {parsed.table} · {parsed.rows.length} 行 · 币种 {parsed.currency} · 合计{" "}
              {yuan(parsed.total_cents)}
            </p>
          </div>
        )}
      </section>

      <section className="w-full rounded-2xl border border-slate-200 p-4">
        <h2 className="text-sm font-medium text-slate-800">T25 收款差异对账（按分复算）</h2>
        <div className="mt-3 flex gap-2">
          <button
            data-testid="recon-a"
            className="rounded-lg bg-slate-900 px-3 py-1.5 text-xs text-white"
            onClick={() => void runRecon("A")}
          >
            运行样例 A（正常对账）
          </button>
          <button
            data-testid="recon-b"
            className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-700"
            onClick={() => void runRecon("B")}
          >
            运行样例 B（重复单号）
          </button>
        </div>
        {reconError && (
          <p data-testid="recon-error" className="mt-2 text-xs text-red-600">
            {reconError}
          </p>
        )}
        {recon && (
          <div data-testid="recon-result" className="mt-3 text-xs text-slate-700">
            <p className="font-medium">
              样例 {reconCase} ·{" "}
              {recon.needs_review
                ? "存在待复核分组（净差留空，禁止定稿）"
                : `净差：${yuan(recon.net_difference_cents ?? 0)}`}
            </p>
            <ul className="mt-2 flex flex-col gap-1">
              {recon.groups.map((g) => (
                <li
                  key={`${g.store}-${g.date}-${g.doc_no}`}
                  className="flex items-center justify-between rounded-lg bg-slate-50 px-3 py-1.5"
                >
                  <span>
                    {g.store} · {g.date} · #{g.doc_no}
                  </span>
                  <span>
                    {STATUS_LABEL[g.status] ?? g.status} · 流水 {yuan(g.flow_cents)} / 台账{" "}
                    {yuan(g.ledger_cents)}
                  </span>
                </li>
              ))}
            </ul>
          </div>
        )}
      </section>

      <section className="w-full rounded-2xl border border-slate-200 p-4">
        <h2 className="text-sm font-medium text-slate-800">
          T25–T29 真实 OOXML 文档导出（原子写入 + SQLite 查单回执）
        </h2>
        <div className="mt-3 flex flex-wrap gap-2">
          <button
            data-testid="export-recon-a"
            className="rounded-lg bg-slate-900 px-3 py-1.5 text-xs text-white"
            onClick={() => void runExport("recon_a")}
          >
            导出对账 A (.xlsx)
          </button>
          <button
            data-testid="export-recon-b"
            className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-700"
            onClick={() => void runExport("recon_b")}
          >
            导出对账 B (.xlsx)
          </button>
          <button
            data-testid="export-weekly-c"
            className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-700"
            onClick={() => void runExport("weekly_c")}
          >
            导出周报 C (.pptx)
          </button>
          <button
            data-testid="export-minutes-d"
            className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-700"
            onClick={() => void runExport("minutes_d")}
          >
            导出纪要 D (.docx)
          </button>
        </div>
        {exportError && (
          <p data-testid="export-error" className="mt-2 text-xs text-red-600">
            {exportError}
          </p>
        )}
        {exported && (
          <p data-testid="export-result" className="mt-2 break-all text-xs text-emerald-700">
            已导出 {exported.format.toUpperCase()}（{exported.byte_size} 字节）· 回执 {exported.receipt_id} · SHA-256{" "}
            {exported.sha256.slice(0, 16)}… · {exported.path}
          </p>
        )}
      </section>
    </div>
  );
}

export default LegacySampleLab;
