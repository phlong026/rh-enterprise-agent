// 左侧文字导航（图 01）：视图切换入口；工作区自检信息固定在底部。
import type { WorkspaceInfo } from "../lib/bridge";

export const NAV_ITEMS = [
  { id: "home", label: "新任务" },
  { id: "search", label: "搜索" },
  { id: "projects", label: "项目" },
  { id: "skills", label: "本地技能" },
  { id: "timers", label: "定时任务" },
] as const;

export type ViewId = (typeof NAV_ITEMS)[number]["id"];

export const RECENT_TASKS = ["整理项目周报", "核对本月收款", "审阅采购合同"];

interface SidebarProps {
  active: ViewId;
  onSelect: (id: ViewId) => void;
  onOpenSettings: () => void;
  workspace: WorkspaceInfo | null;
  workspaceError: string | null;
}

function Sidebar({ active, onSelect, onOpenSettings, workspace, workspaceError }: SidebarProps) {
  return (
    <aside className="flex w-60 shrink-0 flex-col border-r border-slate-200 bg-slate-50/80 px-4 py-5">
      <div className="flex items-center gap-2 px-2">
        <span className="text-lg">⛰️</span>
        <span className="text-base font-semibold tracking-wide">荣赫智能</span>
        <span className="text-slate-400">⌄</span>
      </div>

      <nav className="mt-6 flex flex-col gap-1" aria-label="主导航">
        {NAV_ITEMS.map((item) => (
          <button
            key={item.id}
            data-testid={`nav-${item.id}`}
            aria-current={active === item.id ? "page" : undefined}
            onClick={() => onSelect(item.id)}
            className={
              "rounded-lg px-3 py-2 text-left text-sm transition-colors " +
              (active === item.id
                ? "bg-slate-900 text-white"
                : "text-slate-700 hover:bg-slate-200/60")
            }
          >
            {item.label}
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
        <button
          data-testid="open-settings"
          className="text-slate-400 hover:text-slate-600"
          title="账号与使用设置"
          onClick={onOpenSettings}
        >
          ⚙️
        </button>
      </div>

      {/* 工作区自检：AC01 可见证据（T10 迁入设置页） */}
      <p
        className={
          "mt-3 px-2 text-[10px] leading-relaxed " +
          (workspaceError ? "text-red-500" : "text-slate-400")
        }
      >
        {workspaceError
          ? `工作区自检失败：${workspaceError}`
          : workspace
            ? `工作区已就绪：${workspace.identifier}`
            : "正在检查工作区…"}
      </p>
    </aside>
  );
}

export default Sidebar;
