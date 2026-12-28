import { invoke } from "@tauri-apps/api/core";

export type SkillKind = "weekly" | "recon" | "minutes";
export type SampleSkillKind = SkillKind | "weekly-v2" | "needs-adaptation";
export type TrialSkillSource = "builtin" | "enterprise" | "personal";
type StoredSkillState = "installed" | "pending_activation" | "active" | "standby" | "disabled" | "quarantined";
// needs_recheck 仅是当前工作台的选用限制，不写回宿主安装状态。
export type TrialSkillState = StoredSkillState | "needs_recheck";

export type WorkflowStep =
  | { tool: "require_columns"; source: number; columns: string[] }
  | { tool: "require_photos"; count: number }
  | { tool: "set_slide"; page: number; title: string; note: string }
  | { tool: "check_variance"; limit_cents: number }
  | { tool: "check_progress"; lag_pp: number }
  | { tool: "check_owners" }
  | { tool: "add_checklist"; text: string };

export interface TrialSkill {
  skill_id: string;
  name: string;
  version: string;
  digest: string;
  kind: SkillKind;
  title: string;
  note: string;
  activation_id: string;
  source: TrialSkillSource;
  state: TrialSkillState;
  description: string;
  project?: string;
  master?: string;
  resource_rights?: {
    path: string;
    bytes: number;
    sha256: string;
    owner: string;
    license: string;
    scope: "personal-readonly";
    distribution: "internal-only" | "granted";
    evidence: string;
    derived_from?: string;
  }[];
  license: string;
  files: [string, number][];
  workflow?: WorkflowStep[];
  mandatory: boolean;
  pinned: boolean;
  reason: string;
  receipt: {
    request_id: string;
    executor: string;
    digest: string;
    skill_id: string;
    version: string;
    policy: string;
    loaded_at: number;
  } | null;
}

export interface SkillUpload {
  filename: string;
  payload: string;
}

export interface SkillInspection {
  item: TrialSkill;
  current_version: string | null;
  duplicate: boolean;
  existing?: {
    state: StoredSkillState;
    activation_id?: string;
    verification: "verified" | "copy_invalid" | "receipt_invalid" | "scan_unavailable" | "unconfirmed";
  };
}

// 生效编号来自已存副本。上传原包上的空值不能代替目录中的回执。
export const skillCopyKey = (scope: string | undefined, row: TrialSkill, activation = row.activation_id) =>
  JSON.stringify([scope ?? "local", row.source, row.skill_id, row.version, row.digest, activation ?? ""]);

export type FolderInspection = SkillInspection & { ticket: string | null };

// 文件夹始终由宿主选择和复核。WebView 仅持有本次确认凭据，不接收原件路径。
export const inspectTrialSkillFolder = (scope: string) =>
  invoke<FolderInspection | null>("inspect_trial_skill_folder", { scope });
export const installTrialSkillFolder = (scope: string, ticket: string, digest: string) =>
  invoke<TrialSkill[]>("install_trial_skill_folder", { scope, ticket, digest });
export const openTrialSkillRoot = (scope: string) => invoke<void>("open_trial_skill_root", { scope });

// 永远不接收本机路径，也不在 WebView 解包或执行声明。
export function readSkillFile(file: File): Promise<SkillUpload> {
  if (file.size === 0 || file.size > 16 * 1024 * 1024) {
    return Promise.reject(new Error("请选择非空且不超过 16 MiB 的技能文件"));
  }
  if (file.name.toLowerCase() !== "skill.md" && !file.name.toLowerCase().endsWith(".zip")) {
    return Promise.reject(new Error("请选择 ZIP 或独立的 SKILL.md"));
  }
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    const failed = () => reject(new Error("无法读取技能文件，请重新选择"));
    reader.onerror = failed;
    reader.onabort = failed;
    reader.onload = () => {
      const raw = reader.result;
      if (typeof raw !== "string") return failed();
      // MIME 参数可包含逗号。只取最后一个分隔符后的 Base64，长度必须对应原始字节数。
      const split = raw.lastIndexOf(",");
      if (split < 0 || !raw.slice(0, split).toLowerCase().endsWith(";base64")
        || raw.length - split - 1 !== 4 * Math.ceil(file.size / 3)) return failed();
      resolve({ filename: file.name, payload: raw.slice(split + 1) });
    };
    reader.readAsDataURL(file);
  });
}

export const listTrialSkills = () => invoke<TrialSkill[]>("list_trial_skills");

export type TrialSkillBody = {
  format: "markdown" | "builtin";
  text: string;
  valid_until: number | null;
};

export function readTrialSkillBody(scope: string, item: TrialSkill) {
  const { skill_id, source, version, digest, state } = item;
  return invoke<TrialSkillBody>("read_trial_skill_body", {
    scope, selection: { skill_id, source, version, digest, state },
  });
}
export interface ScanHealth {
  ready: boolean;
  engine: string;
  policy_digest: string;
  checked_at: number;
  reason: string;
}
export const scanHealth = () => invoke<ScanHealth>("trial_skill_scan_health");
export const sampleSkillPackage = (kind: SampleSkillKind) => invoke<SkillUpload>("sample_skill_package", { kind });
export const inspectTrialSkill = (file: SkillUpload) => invoke<SkillInspection>("inspect_trial_skill", { ...file });
export const installTrialSkill = (file: SkillUpload, digest: string) =>
  invoke<TrialSkill[]>("install_trial_skill", { ...file, digest });
export const activateTrialSkill = (skill: TrialSkill, rollback = false) =>
  invoke<TrialSkill[]>("activate_trial_skill", { skillId: skill.skill_id, digest: skill.digest, rollback });
export const disableTrialSkill = (skill: TrialSkill) =>
  invoke<TrialSkill[]>("disable_trial_skill", { skillId: skill.skill_id, digest: skill.digest });
export const pinTrialSkill = (skill: TrialSkill) =>
  invoke<TrialSkill[]>("pin_trial_skill", { skillId: skill.skill_id, pinned: !skill.pinned });
export const syncEnterpriseSkills = () => invoke<TrialSkill[]>("sync_enterprise_skills");


export interface TrialSkillMatch {
  candidates: (Pick<TrialSkill, "skill_id" | "name" | "description" | "source" | "version"> & {
    score: number;
    name_conflict: boolean;
  })[];
  notice: string | null;
  local_only: boolean;
}

export const matchTrialSkills = (query: string, project = "") => invoke<TrialSkillMatch>("match_trial_skills", { query, project });
export const inProject = (s: TrialSkill, project: string) => !s.project || s.project === project.trim();
