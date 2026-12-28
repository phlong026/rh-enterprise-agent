// 搜索视图（R06 / T06）：关键词 + 项目过滤；清除选择清空全部条件与结果；
// 失效提示（授权收回）由后端返回，前端只如实展示。
import { useEffect, useRef, useState } from "react";
import { listProjects, searchLocal, type SearchOutcome } from "../lib/bridge";

interface SearchViewProps {
  initialQuery?: string;
}

function SearchView({ initialQuery = "" }: SearchViewProps) {
  const [query, setQuery] = useState(initialQuery);
  const [project, setProject] = useState<string>("");
  const [projects, setProjects] = useState<string[]>([]);
  const [outcome, setOutcome] = useState<SearchOutcome | null>(null);
  const [error, setError] = useState<string | null>(null);
  // 请求世代号：清除或发起新搜索时递增，丢弃过期响应（修复 PR#6 P2）
  const searchGenRef = useRef(0);

  useEffect(() => {
    listProjects()
      .then(setProjects)
      .catch((err) => setError(String(err)));
  }, []);

  async function runSearch(q = query, p = project) {
    const gen = ++searchGenRef.current;
    setError(null);
    try {
      const res = await searchLocal(q, p || null);
      if (gen !== searchGenRef.current) return;
      setOutcome(res);
    } catch (err) {
      if (gen !== searchGenRef.current) return;
      setError(String(err));
    }
  }

  function clearSelection() {
    searchGenRef.current += 1;
    setQuery("");
    setProject("");
    setOutcome(null);
    setError(null);
  }

  return (
    <div className="flex w-full max-w-2xl flex-col items-center pt-20">
      <h1 data-testid="view-title" className="text-2xl font-semibold">搜索</h1>

      <div className="mt-6 flex w-full items-center gap-2">
        <input
          data-testid="search-input"
          className="flex-1 rounded-xl border border-slate-200 px-4 py-2 text-sm outline-none"
          placeholder="搜索任务与获准文件"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.nativeEvent.isComposing) void runSearch();
          }}
        />
        <select
          data-testid="project-filter"
          aria-label="项目过滤"
          className="rounded-xl border border-slate-200 px-3 py-2 text-sm"
          value={project}
          onChange={(e) => {
            const p = e.target.value;
            setProject(p);
            void runSearch(query, p);
          }}
        >
          <option value="">全部项目</option>
          {projects.map((p) => (
            <option key={p} value={p}>{p}</option>
          ))}
        </select>
        <button
          data-testid="search-run"
          className="rounded-xl bg-slate-900 px-4 py-2 text-sm text-white"
          onClick={() => void runSearch()}
        >
          搜索
        </button>
        <button
          data-testid="search-clear"
          className="rounded-xl border border-slate-200 px-3 py-2 text-sm text-slate-500"
          onClick={clearSelection}
        >
          清除选择
        </button>
      </div>

      {error && (
        <p data-testid="search-error" className="mt-4 text-sm text-red-500">
          {error}
        </p>
      )}
      {outcome?.notice && (
        <p data-testid="search-notice" className="mt-4 text-sm text-slate-400">
          {outcome.notice}
        </p>
      )}

      <ul data-testid="search-results" className="mt-6 w-full">
        {outcome?.hits.map((hit, i) => (
          <li
            key={`${hit.project}-${hit.title}-${hit.file_name}-${i}`}
            data-testid="search-hit"
            className="flex items-center justify-between rounded-xl border border-slate-100 px-4 py-3 text-sm"
          >
            <span className="text-slate-700">{hit.title}</span>
            <span className="text-xs text-slate-400">
              {hit.project}
              {hit.file_name ? ` · ${hit.file_name}` : ""}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}

export default SearchView;
