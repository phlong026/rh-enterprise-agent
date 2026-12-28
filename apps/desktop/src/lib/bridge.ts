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

// ---- 搜索与项目（T06）----

export interface SearchHit {
  project: string;
  title: string;
  file_name: string;
}

export interface SearchOutcome {
  hits: SearchHit[];
  notice: string | null;
}

export const searchLocal = (
  query: string,
  project: string | null,
): Promise<SearchOutcome> => invoke("search_local", { query, project });

export const listProjects = (): Promise<string[]> => invoke("list_projects");

// ---- 今日任务看板（T07）----

export type TaskStatus =
  | "created"
  | "running"
  | "waiting_confirm"
  | "done"
  | "failed"
  | "cancelled";

export interface TaskCard {
  task_id: string;
  title: string;
  status: TaskStatus;
  last_seq: number;
}

export interface TodayBoard {
  waiting_confirm: TaskCard[];
  running: TaskCard[];
  done: TaskCard[];
}

export const todayBoard = (): Promise<TodayBoard> => invoke("today_board");

export const advanceTask = (
  taskTitle: string,
  kind: string,
): Promise<TodayBoard> => invoke("advance_task", { taskTitle, kind });

// ---- 本地技能中心（T08）----

export type SkillSource = "builtin" | "enterprise" | "personal";
export type SkillState =
  | "installed"
  | "pending_activation"
  | "usable"
  | "quarantined"
  | "disabled";

export interface SkillRow {
  skill_id: string;
  name: string;
  source: SkillSource;
  version: string;
  digest: string;
  state: SkillState;
  mandatory: boolean;
  activation_request: string | null;
}

export const searchSkills = (
  source: SkillSource | null,
  query: string,
): Promise<SkillRow[]> => invoke("search_skills", { source, query });

export const setSkillEnabled = (
  skillId: string,
  enabled: boolean,
): Promise<SkillRow[]> => invoke("set_skill_enabled", { skillId, enabled });

export const requestSkillActivation = (
  skillId: string,
): Promise<SkillRow[]> => invoke("request_skill_activation", { skillId });

// ---- 预览框架与请求隔离（T09）----

export interface RenderedPage {
  request_id: string;
  subject: string;
  task_id: string;
  artifact_id: string;
  revision: number;
  page: number;
  total_pages: number;
  content: string;
}

export const previewPage = (taskId: string, page: number): Promise<RenderedPage> =>
  invoke("preview_page", { taskId, page });

export const finalizePreview = (presentedRevision: number): Promise<string> =>
  invoke("finalize_preview", { presentedRevision });

export const replaceSampleFile = (): Promise<number> => invoke("replace_sample_file");

// ---- 账号与使用设置（T10）----

export interface UsageSettings {
  mode: "standalone" | "managed";
  model_route: string;
  gateway_url: string | null;
  data_dir: string;
  scope: string;
}

export const fetchUsageSettings = (): Promise<UsageSettings> =>
  invoke("usage_settings");

export const switchIdentityMode = (mode: "standalone" | "managed"): Promise<UsageSettings> =>
  invoke("switch_identity_mode", { mode });

export const setGatewayUrl = (url: string): Promise<UsageSettings> =>
  invoke("set_gateway_url", { url });

export const signOut = (): Promise<UsageSettings> => invoke("sign_out");
