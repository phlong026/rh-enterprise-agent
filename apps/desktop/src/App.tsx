// 工作台外壳（R05 / T05）：文字导航切换视图；草稿、滚动位置与文件选择按视图保留。
// 全局仅保留当前视图与草稿索引；任务详情订阅与最近任务恢复由 T07 接管。
import { useEffect, useRef, useState } from "react";
import Sidebar, { type ViewId } from "./components/Sidebar";
import HomeView from "./views/HomeView";
import PlaceholderView from "./views/PlaceholderView";
import PreviewView from "./views/PreviewView";
import ProjectsView from "./views/ProjectsView";
import SearchView from "./views/SearchView";
import SettingsView from "./views/SettingsView";
import SkillsView from "./views/SkillsView";
import {
  fetchWorkspace,
  listSamples,
  submitTask,
  type SampleFile,
  type TaskSubmission,
  type WorkspaceInfo,
} from "./lib/bridge";

const VIEW_META: Record<ViewId, { title: string; description: string; ownerTask: string }> = {
  home: { title: "新任务", description: "", ownerTask: "" },
  search: { title: "搜索", description: "本地索引标题和获准文件名，按项目过滤。", ownerTask: "T06" },
  projects: { title: "项目", description: "按项目找回资料、任务与成果。", ownerTask: "T06" },
  skills: { title: "本地技能", description: "区分来源、版本与生效状态。", ownerTask: "T08" },
  timers: { title: "定时任务", description: "低风险周期任务（首期隐藏入口）。", ownerTask: "T39" },
};

const emptyDrafts: Record<ViewId, string> = { home: "", search: "", projects: "", skills: "", timers: "" };

/** 任务上下文视图：文件预览（图 04）与设置（图 01 齿轮），由入口进入，不在主导航 */
type AppView = ViewId | "preview" | "settings";

function App() {
  const [view, setView] = useState<AppView>("home");
  const [previewTaskId, setPreviewTaskId] = useState<string>("");
  const [drafts, setDrafts] = useState(emptyDrafts);
  const [files, setFiles] = useState<SampleFile[]>([]);
  const [submitting, setSubmitting] = useState(false);
  const [receipt, setReceipt] = useState<TaskSubmission | null>(null);
  const [boardRefresh, setBoardRefresh] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [workspace, setWorkspace] = useState<WorkspaceInfo | null>(null);
  const [workspaceError, setWorkspaceError] = useState<string | null>(null);

  // 滚动位置按视图记忆（AC05A）
  const mainRef = useRef<HTMLElement | null>(null);
  const scrollMem = useRef<Partial<Record<AppView, number>>>({});
  const prevView = useRef<AppView>("home");

  useEffect(() => {
    fetchWorkspace()
      .then(setWorkspace)
      .catch((err) => setWorkspaceError(String(err)));
  }, []);

  useEffect(() => {
    const el = mainRef.current;
    if (!el) return;
    scrollMem.current[prevView.current] = el.scrollTop;
    prevView.current = view;
    el.scrollTop = scrollMem.current[view] ?? 0;
  }, [view]);

  const setDraft = (v: ViewId, s: string) =>
    setDrafts((d) => ({ ...d, [v]: s }));

  function openPreview(taskId: string) {
    setPreviewTaskId(taskId);
    setView("preview");
  }

  async function handleSubmit() {
    // 输入卡只在导航视图（预览页无草稿）
    const v: ViewId = view === "preview" || view === "settings" ? "home" : view;
    const submittedRaw = drafts[v];
    const title = submittedRaw.trim();
    if (submitting || !title) return;
    setSubmitting(true);
    setError(null);
    try {
      const result = await submitTask(title);
      setReceipt(result);
      setBoardRefresh((n) => n + 1);
      // 仅在草稿未被用户在提交期间修改时清空（修复 PR#6 P2）
      setDrafts((d) => (d[v] === submittedRaw ? { ...d, [v]: "" } : d));
    } catch (err) {
      setError(String(err));
    } finally {
      setSubmitting(false);
    }
  }

  async function handlePickFiles() {
    try {
      setFiles(await listSamples());
    } catch (err) {
      setError(String(err));
    }
  }

  const meta = VIEW_META[view === "preview" || view === "settings" ? "home" : view];

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-white text-slate-900">
      <Sidebar
        active={view === "preview" || view === "settings" ? "home" : view}
        onSelect={setView}
        onOpenSettings={() => setView("settings")}
        workspace={workspace}
        workspaceError={workspaceError}
      />

      <main
        ref={mainRef}
        data-testid="main-scroll"
        className="relative flex flex-1 flex-col items-center justify-center overflow-y-auto px-10"
      >
        {view === "home" ? (
          <HomeView
            draft={drafts.home}
            onDraftChange={(v) => setDraft("home", v)}
            onSubmit={handleSubmit}
            onPickFiles={handlePickFiles}
            files={files}
            onRemoveFile={(id) =>
              setFiles((fs) => fs.filter((f) => f.id !== id))
            }
            submitting={submitting}
            receipt={receipt}
            boardRefresh={boardRefresh}
            error={error}
            onPreview={openPreview}
          />
        ) : view === "search" ? (
          <SearchView />
        ) : view === "projects" ? (
          <ProjectsView />
        ) : view === "skills" ? (
          <SkillsView />
        ) : view === "preview" ? (
          <PreviewView taskId={previewTaskId} onBack={() => setView("home")} />
        ) : view === "settings" ? (
          <SettingsView />
        ) : (
          <PlaceholderView
            title={meta.title}
            description={meta.description}
            ownerTask={meta.ownerTask}
          />
        )}
      </main>
    </div>
  );
}

export default App;
