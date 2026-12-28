// 宿主桥：前端与 Rust 的唯一通道。文件选择、任务提交都不直接接触磁盘。
import { invoke } from "@tauri-apps/api/core";

export interface SampleFile {
  id: string;
  name: string;
  kind: string;
  note: string;
}

export interface TaskSubmission {
  task_id: string;
  title: string;
}

export interface WorkspaceInfo {
  identifier: string;
  data_root: string;
  subdirs: string[];
}

export const listSamples = (): Promise<SampleFile[]> => invoke("list_samples");

export const submitTask = (title: string): Promise<TaskSubmission> =>
  invoke("submit_task", { title });

export const fetchWorkspace = (): Promise<WorkspaceInfo> =>
  invoke("workspace_info");
