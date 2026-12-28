// 账号与使用设置（R10 / T10）：
// 单机/受管身份切换（AC10A：目录、模型路由、权限随模式切换）；
// 敏感项按策略锁定（AC10B：受管模型路由锁定、网关仅限批准地址、拒绝时保留旧配置）。
import { useEffect, useState } from "react";
import {
  fetchUsageSettings,
  setGatewayUrl,
  signOut,
  switchIdentityMode,
  type UsageSettings,
} from "../lib/bridge";

const MODE_LABEL: Record<string, string> = {
  standalone: "单机身份",
  managed: "受管身份",
};

function SettingsView() {
  const [settings, setSettings] = useState<UsageSettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [gatewayDraft, setGatewayDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState<"switch" | "signout" | null>(null);

  useEffect(() => {
    fetchUsageSettings()
      .then(setSettings)
      .catch((err) => setError(String(err)));
  }, []);

  async function run(fn: () => Promise<UsageSettings>, ok?: string) {
    if (busy) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      setSettings(await fn());
      if (ok) setNotice(ok);
    } catch (err) {
      // 拒绝时保留旧配置：settings 状态不变，仅展示错误（AC10B）
      setError(String(err));
    } finally {
      setBusy(false);
      setConfirming(null);
    }
  }

  if (error && !settings) {
    return <p data-testid="settings-error" className="text-sm text-red-500">{error}</p>;
  }
  if (!settings) {
    return <p className="text-xs text-slate-300">正在加载设置…</p>;
  }

  const managed = settings.mode === "managed";

  return (
    <div className="flex w-full max-w-2xl flex-col items-center pt-16">
      <h1 data-testid="view-title" className="text-2xl font-semibold">账号与使用设置</h1>

      <div data-testid="settings-card" className="mt-6 w-full rounded-2xl border border-slate-200 p-5 text-sm">
        <div className="flex items-center justify-between">
          <span className="text-slate-500">当前身份</span>
          <span data-testid="mode-badge" className="rounded-full bg-slate-100 px-3 py-1 text-xs text-slate-700">
            {MODE_LABEL[settings.mode]}
          </span>
        </div>

        <div className="mt-3 flex items-center justify-between">
          <span className="text-slate-500">工作目录</span>
          <code data-testid="data-dir" className="text-xs text-slate-600">{settings.data_dir}</code>
        </div>

        <div className="mt-3 flex items-center justify-between">
          <span className="text-slate-500">模型路由</span>
          <span data-testid="model-route" className="text-xs text-slate-600">
            {settings.model_route}
            {managed && <span title="企业策略锁定"> 🔒</span>}
          </span>
        </div>

        <div className="mt-3 flex items-center justify-between">
          <span className="text-slate-500">权限范围</span>
          <span data-testid="scope" className="text-xs text-slate-600">{settings.scope}</span>
        </div>

        <div className="mt-3 flex items-center justify-between gap-3">
          <span className="shrink-0 text-slate-500">网关地址</span>
          <div className="flex flex-1 items-center gap-2">
            <code data-testid="gateway-current" className="text-xs text-slate-600">
              {settings.gateway_url ?? "—（单机无网关）"}
            </code>
            <input
              data-testid="gateway-input"
              className="flex-1 rounded-lg border border-slate-200 px-2 py-1 text-xs"
              placeholder={managed ? "https://gateway.ronghe.local" : "单机模式不可配置"}
              disabled={!managed || busy}
              value={gatewayDraft}
              onChange={(e) => setGatewayDraft(e.target.value)}
            />
            <button
              data-testid="gateway-save"
              className="rounded-lg bg-slate-900 px-2 py-1 text-[10px] text-white disabled:opacity-40"
              disabled={!managed || busy || !gatewayDraft.trim()}
              onClick={() => void run(() => setGatewayUrl(gatewayDraft.trim()), "网关已更新")}
            >
              保存
            </button>
          </div>
        </div>
      </div>

      {notice && <p data-testid="settings-notice" className="mt-3 text-sm text-emerald-600">{notice}</p>}
      {error && <p data-testid="settings-reject" className="mt-3 text-sm text-red-500">{error}</p>}

      <div className="mt-5 flex gap-3">
        <button
          data-testid="switch-mode"
          className="rounded-xl border border-slate-200 px-4 py-1.5 text-sm text-slate-600 disabled:opacity-40"
          disabled={busy}
          onClick={() => setConfirming("switch")}
        >
          {managed ? "切回单机身份" : "切换到受管身份"}
        </button>
        <button
          data-testid="signout"
          className="rounded-xl border border-slate-200 px-4 py-1.5 text-sm text-slate-600 disabled:opacity-40"
          disabled={busy || !managed}
          onClick={() => setConfirming("signout")}
        >
          注销
        </button>
      </div>

      {confirming && (
        <div data-testid="confirm-bar" className="mt-3 flex items-center gap-2 text-sm text-slate-600">
          <span>
            {confirming === "switch"
              ? "确认切换身份？目录、模型路由与权限将随模式切换。"
              : "确认注销受管身份？将还原为单机默认设置。"}
          </span>
          <button
            data-testid="confirm-yes"
            className="rounded-lg bg-slate-900 px-3 py-1 text-xs text-white"
            disabled={busy}
            onClick={() =>
              void run(
                confirming === "switch"
                  ? () => switchIdentityMode(managed ? "standalone" : "managed")
                  : () => signOut(),
                confirming === "switch" ? "身份已切换" : "已注销受管身份",
              )
            }
          >
            确认
          </button>
          <button
            data-testid="confirm-no"
            className="rounded-lg border border-slate-200 px-3 py-1 text-xs"
            onClick={() => setConfirming(null)}
          >
            取消
          </button>
        </div>
      )}
    </div>
  );
}

export default SettingsView;
