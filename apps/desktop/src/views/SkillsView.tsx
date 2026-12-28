// 本地技能中心（图 03，R08 / T08）：
// 企业技能 / 我的技能 两个分组 + 搜索同名技能（来源徽标区分）。
// 企业强制技能不可停用（按钮禁用并说明原因）；未就绪版本不可选择（AC08A/B）。
import { useEffect, useMemo, useRef, useState } from "react";
import {
  requestSkillActivation,
  searchSkills,
  setSkillEnabled,
  type SkillRow,
  type SkillSource,
  type SkillState,
} from "../lib/bridge";

const TABS: { id: "enterprise" | "personal"; label: string; sources: SkillSource[] }[] = [
  { id: "enterprise", label: "企业技能", sources: ["builtin", "enterprise"] },
  { id: "personal", label: "我的技能", sources: ["personal"] },
];

const SOURCE_LABEL: Record<SkillSource, string> = {
  builtin: "内置",
  enterprise: "企业",
  personal: "个人",
};

const STATE_LABEL: Record<SkillState, string> = {
  installed: "已安装",
  pending_activation: "待生效",
  usable: "可使用",
  quarantined: "已隔离",
  disabled: "已停用",
};

function stateBadgeClass(state: SkillState): string {
  switch (state) {
    case "usable":
      return "bg-emerald-100 text-emerald-700";
    case "pending_activation":
      return "bg-amber-100 text-amber-700";
    case "quarantined":
      return "bg-red-100 text-red-700";
    case "disabled":
      return "bg-slate-200 text-slate-500";
    default:
      return "bg-sky-100 text-sky-700";
  }
}

function SkillsView() {
  const [tab, setTab] = useState<"enterprise" | "personal">("enterprise");
  const [query, setQuery] = useState("");
  // 保存完整目录，渲染时按当前 tab 与 query 过滤（修复 PR#8 / PR#11 三条 P2）
  const [allSkills, setAllSkills] = useState<SkillRow[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const reqGenRef = useRef(0);

  const sources: SkillSource[] = TABS.find((t) => t.id === tab)!.sources;

  async function reload() {
    const gen = ++reqGenRef.current;
    setError(null);
    try {
      const all = await searchSkills(null, "");
      if (gen !== reqGenRef.current) return;
      setAllSkills(all);
    } catch (err) {
      if (gen !== reqGenRef.current) return;
      setError(String(err));
    }
  }

  useEffect(() => {
    void reload();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tab]);

  async function withBusy(fn: () => Promise<SkillRow[]>) {
    if (busy) return;
    const gen = ++reqGenRef.current;
    setBusy(true);
    setError(null);
    try {
      const all = await fn();
      if (gen !== reqGenRef.current) return;
      setAllSkills(all);
    } catch (err) {
      if (gen !== reqGenRef.current) return;
      setError(String(err));
      await reload();
    } finally {
      if (gen === reqGenRef.current) setBusy(false);
    }
  }

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return allSkills
      .filter((s) => sources.includes(s.source))
      .filter((s) => q === "" || s.name.toLowerCase().includes(q));
  }, [allSkills, sources, query]);

  return (
    <div className="flex w-full max-w-2xl flex-col items-center pt-16">
      <h1 data-testid="view-title" className="text-2xl font-semibold">本地技能</h1>

      <div className="mt-4 flex items-center gap-2">
        {TABS.map((t) => (
          <button
            key={t.id}
            data-testid={`tab-${t.id}`}
            className={
              "rounded-full px-4 py-1.5 text-sm " +
              (tab === t.id ? "bg-slate-900 text-white" : "bg-slate-100 text-slate-600")
            }
            onClick={() => setTab(t.id)}
          >
            {t.label}
          </button>
        ))}
        <input
          data-testid="skill-search"
          className="ml-4 w-52 rounded-xl border border-slate-200 px-3 py-1.5 text-sm outline-none"
          placeholder="搜索技能"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
      </div>

      {error && (
        <p data-testid="skills-error" className="mt-3 text-sm text-red-500">{error}</p>
      )}

      <ul data-testid="skill-list" className="mt-6 grid w-full grid-cols-2 gap-3">
        {filtered.map((s) => (
          <li
            key={s.skill_id}
            data-testid={`skill-${s.skill_id}`}
            className="rounded-2xl border border-slate-100 px-4 py-3"
          >
            <div className="flex items-center justify-between">
              <span className="text-sm font-medium text-slate-700">{s.name}</span>
              <span
                data-testid={`state-${s.skill_id}`}
                className={"rounded-full px-2 py-0.5 text-[10px] " + stateBadgeClass(s.state)}
              >
                {STATE_LABEL[s.state]}
              </span>
            </div>
            <div className="mt-1 flex items-center justify-between text-[10px] text-slate-400">
              <span>
                {SOURCE_LABEL[s.source]} · v{s.version}
                {s.activation_request ? " · 回执待核" : ""}
              </span>
              <span className="flex gap-1">
                {s.state === "installed" && (
                  <button
                    data-testid={`activate-${s.skill_id}`}
                    className="rounded-lg bg-sky-600 px-2 py-1 text-[10px] text-white disabled:opacity-40"
                    disabled={busy}
                    onClick={() => void withBusy(() => requestSkillActivation(s.skill_id))}
                  >
                    请求生效
                  </button>
                )}
                <button
                  data-testid={`toggle-${s.skill_id}`}
                  className="rounded-lg border border-slate-200 px-2 py-1 text-[10px] text-slate-600 disabled:opacity-40"
                  disabled={busy || s.mandatory}
                  title={
                    s.mandatory
                      ? "企业强制技能，不可停用；如有问题请联系企业管理员"
                      : undefined
                  }
                  onClick={() =>
                    void withBusy(() => setSkillEnabled(s.skill_id, s.state === "disabled"))
                  }
                >
                  {s.state === "disabled" ? "启用" : "停用"}
                </button>
              </span>
            </div>
          </li>
        ))}
        {filtered.length === 0 && (
          <li className="col-span-2 text-center text-xs text-slate-300">暂无技能</li>
        )}
      </ul>
    </div>
  );
}

export default SkillsView;
