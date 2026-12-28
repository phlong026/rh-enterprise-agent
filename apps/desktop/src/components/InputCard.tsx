// 任务输入卡（图 01）：草稿、IME 安全提交、单飞防重、受控样本文件条。
import { useRef, type KeyboardEvent } from "react";
import type { SampleFile } from "../lib/bridge";

interface InputCardProps {
  value: string;
  onChange: (value: string) => void;
  onSubmit: () => void;
  onPickFiles: () => void;
  files: SampleFile[];
  onRemoveFile: (id: string) => void;
  submitting: boolean;
}

function InputCard({
  value,
  onChange,
  onSubmit,
  onPickFiles,
  files,
  onRemoveFile,
  submitting,
}: InputCardProps) {
  // IME 组合中（中文选词）时回车不提交（AC05B）
  const composingRef = useRef(false);

  function handleKeyDown(e: KeyboardEvent<HTMLInputElement>) {
    if (e.key !== "Enter") return;
    if (composingRef.current || e.nativeEvent.isComposing) {
      e.preventDefault();
      return;
    }
    e.preventDefault();
    onSubmit();
  }

  return (
    <div className="w-full">
      <div className="rounded-2xl border border-slate-200 bg-white p-4 shadow-sm">
        <input
          data-testid="task-input"
          className="w-full bg-transparent text-sm text-slate-700 outline-none"
          placeholder="描述任务，或将文件拖到这里"
          value={value}
          onChange={(e) => onChange(e.target.value)}
          onCompositionStart={() => {
            composingRef.current = true;
          }}
          onCompositionEnd={() => {
            composingRef.current = false;
          }}
          onKeyDown={handleKeyDown}
        />

        {files.length > 0 && (
          <div className="mt-2 flex flex-wrap gap-2">
            {files.map((f) => (
              <span
                key={f.id}
                data-testid={`file-chip-${f.id}`}
                className="flex items-center gap-1 rounded-full bg-slate-100 px-3 py-1 text-xs text-slate-600"
                title={f.note}
              >
                📄 {f.name}
                <button
                  aria-label={`移除 ${f.name}`}
                  className="text-slate-400 hover:text-slate-600"
                  onClick={() => onRemoveFile(f.id)}
                >
                  ×
                </button>
              </span>
            ))}
          </div>
        )}

        <div className="mt-3 flex items-center gap-3 text-xs text-slate-400">
          <button
            data-testid="pick-files"
            className="hover:text-slate-600"
            onClick={onPickFiles}
          >
            ＋ 本机文件
          </button>
          <span title="技能选择在 T14 打通">本地技能</span>
          <button
            data-testid="send-task"
            aria-label="发送任务"
            className="ml-auto flex h-8 w-8 items-center justify-center rounded-full bg-slate-900 text-white disabled:opacity-40"
            disabled={submitting || !value.trim()}
            onClick={onSubmit}
          >
            ↑
          </button>
        </div>
      </div>
    </div>
  );
}

export default InputCard;
