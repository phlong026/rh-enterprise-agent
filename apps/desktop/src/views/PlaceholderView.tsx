// 占位视图：搜索/项目/本地技能/定时任务在 T06、T08、T09、T10 逐个实现。
interface PlaceholderViewProps {
  title: string;
  description: string;
  ownerTask: string;
}

function PlaceholderView({ title, description, ownerTask }: PlaceholderViewProps) {
  return (
    <div className="flex w-full max-w-2xl flex-col items-center pt-24">
      <h1 data-testid="view-title" className="text-2xl font-semibold">{title}</h1>
      <p className="mt-4 text-sm text-slate-500">{description}</p>
      <p className="mt-2 text-xs text-slate-400">由 {ownerTask} 实现</p>
    </div>
  );
}

export default PlaceholderView;
