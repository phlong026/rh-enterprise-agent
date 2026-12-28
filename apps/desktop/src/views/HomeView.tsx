// 首页（图 01）：主语 + 输入卡；提交回执与错误就地可见。
import InputCard from "../components/InputCard";
import TodayBoardView from "../components/TodayBoard";
import type { SampleFile, TaskSubmission } from "../lib/bridge";

interface HomeViewProps {
  draft: string;
  onDraftChange: (v: string) => void;
  onSubmit: () => void;
  onPickFiles: () => void;
  files: SampleFile[];
  onRemoveFile: (id: string) => void;
  submitting: boolean;
  receipt: TaskSubmission | null;
  boardRefresh?: number;
  error: string | null;
  onPreview: (taskId: string) => void;
}

function HomeView(props: HomeViewProps) {
  return (
    <div className="flex w-full max-w-2xl flex-col items-center">
      <h1 className="text-4xl font-semibold tracking-wide">
        有什么工作，交给我。
      </h1>

      <div className="mt-10 w-full">
        <InputCard
          value={props.draft}
          onChange={props.onDraftChange}
          onSubmit={props.onSubmit}
          onPickFiles={props.onPickFiles}
          files={props.files}
          onRemoveFile={props.onRemoveFile}
          submitting={props.submitting}
        />
      </div>

      {props.receipt && (
        <p data-testid="task-receipt" className="mt-4 text-sm text-emerald-600">
          任务已创建：{props.receipt.title}（{props.receipt.task_id}）
        </p>
      )}
      {props.error && (
        <p data-testid="task-error" className="mt-4 text-sm text-red-500">
          提交失败：{props.error}
        </p>
      )}

      <TodayBoardView onPreview={props.onPreview} refreshToken={props.boardRefresh} />

      <p className="mt-6 text-sm text-slate-400">
        继续整理项目周报 →（恢复最近任务在 T07 打通）
      </p>
    </div>
  );
}

export default HomeView;
