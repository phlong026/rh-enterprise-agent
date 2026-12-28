import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

/**
 * T01 工作台外壳：图 01 的静态骨架。
 * 仅渲染品牌、导航与占位输入；真实交互（文件选择、发送、路由）由 T05 实现。
 */
interface WorkspaceInfo {
  identifier: string;
  data_root: string;
  subdirs: string[];
}

const NAV_ITEMS = ["新任务", "搜索", "项目", "本地技能", "定时任务"];
const RECENT_TASKS = ["整理项目周报", "核对本月收款", "审阅采购合同"];

function App() {
  const [workspace, setWorkspace] = useState<WorkspaceInfo | null>(null);
  const [workspaceError, setWorkspaceError] = useState<string | null>(null);

  useEffect(() => {
    invoke<WorkspaceInfo>("workspace_info")
      .then(setWorkspace)
      .catch((err) => setWorkspaceError(String(err)));
  }, []);

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-white text-slate-900">
      {/* 左侧文字导航栏（图 01） */}
      <aside className="flex w-60 shrink-0 flex-col border-r border-slate-200 bg-slate-50/80 px-4 py-5">
        <div className="flex items-center gap-2 px-2">
          <span className="text-lg">⛰️</span>
          <span className="text-base font-semibold tracking-wide">荣赫智能</span>
          <span className="text-slate-400">⌄</span>
        </div>

        <nav className="mt-6 flex flex-col gap-1">
          {NAV_ITEMS.map((item, i) => (
            <button
              key={item}
              className={
                "rounded-lg px-3 py-2 text-left text-sm transition-colors " +
                (i === 0
                  ? "bg-slate-900 text-white"
                  : "text-slate-700 hover:bg-slate-200/60")
              }
            >
              {item}
            </button>
          ))}
        </nav>

        <div className="mt-8 px-3">
          <p className="text-xs font-medium text-slate-400">最近</p>
          <ul className="mt-2 flex flex-col gap-2">
            {RECENT_TASKS.map((task) => (
              <li key={task} className="text-sm text-slate-600">
                {task}
              </li>
            ))}
          </ul>
        </div>

        <div className="mt-auto flex items-center justify-between px-2 pt-4">
          <div className="flex items-center gap-2">
            <span className="flex h-7 w-7 items-center justify-center rounded-full bg-slate-200 text-xs">
              荣
            </span>
            <span className="text-sm text-slate-700">荣蛭</span>
          </div>
          <span className="text-slate-400" title="设置（T10 实现）">
            ⚙️
          </span>
        </div>
      </aside>

      {/* 主区域：占位输入（T05 接宿主桥） */}
      <main className="relative flex flex-1 flex-col items-center justify-center px-10">
        <h1 className="text-4xl font-semibold tracking-wide">
          有什么工作，交给我。
        </h1>

        <div className="mt-10 w-full max-w-2xl rounded-2xl border border-slate-200 bg-white p-4 shadow-sm">
          <input
            className="w-full bg-transparent text-sm text-slate-600 outline-none"
            placeholder="描述任务，或将文件拖到这里（待 T05 启用）"
            disabled
          />
          <div className="mt-3 flex items-center gap-2 text-xs text-slate-400">
            <span>＋</span>
            <span>本机文件</span>
            <span>本地技能</span>
            <span className="ml-auto">🚫 发送待启用</span>
          </div>
        </div>

        {/* 工作区自检信息：AC01 的可见证据 */}
        <div className="absolute bottom-4 left-0 right-0 px-6 text-center text-xs text-slate-400">
          {workspaceError ? (
            <span className="text-red-500">工作区自检失败：{workspaceError}</span>
          ) : workspace ? (
            <span>
              工作区已就绪：{workspace.identifier} · {workspace.data_root}
            </span>
          ) : (
            <span>正在检查工作区…</span>
          )}
        </div>
      </main>
    </div>
  );
}

export default App;
