import {inProject, type TrialSkill, type TrialSkillMatch} from "./skillRuntime";
import {inferKind, type Draft, type FormatPreference} from "./trial";

type Selection = {
  skill?: TrialSkill;
  error?: string;
  needsMatch?: boolean;
  /** 菜单可以保留同名或待匹配的提示，提交只能使用 skill。 */
  displayName?: string;
};

const unavailable = "所选技能未生效或不适用于当前项目，请重新选择。";
const ambiguous = "无法确定唯一的技能，请在技能菜单中选择来源与版本。";
const duplicate = (name: string): Selection => ({
  displayName: name, error: "有同名技能，请在技能菜单中明确选择来源与版本。"
});

export function visibleSkills(skills: readonly TrialSkill[], project: string) {
  return skills.filter(s => s.state === "active" && inProject(s, project));
}

export function skillPin(skill: TrialSkill): string | undefined {
  return skill.activation_id || skill.digest || undefined;
}

/** 仅在主动选用、填入样例或提交已核对的匹配结果时调用，刷新目录不能改写草稿。 */
export function withSkill(d: Draft, skill: TrialSkill | undefined, preference?: FormatPreference): Draft {
  return {
    ...d,
    preference: skill ? preference : undefined,
    preference_invalid: undefined,
    skill_id: skill?.skill_id ?? "",
    skill_pin: skill && skillPin(skill),
    skill_version: skill?.version,
    skill_digest: skill?.digest,
  };
}

export const preferenceMessage = "项目或偏好已变化，请重新选择技能。";
export function invalidatePreference(d: Draft): Draft {
  // 保留用户材料和描述。在用户明确选择之前，禁止从描述或附件重新推断同一技能。
  return {...withSkill(d, undefined), preference_invalid: true};
}

type Candidate = TrialSkillMatch["candidates"][number];
export function currentScores(visible: readonly TrialSkill[], match?: TrialSkillMatch) {
  const scores = new Map<string, Candidate>();
  if (!match?.local_only) return scores;
  const byId = new Map(visible.map(s => [s.skill_id, s]));
  for (const row of match.candidates) {
    const s = byId.get(row.skill_id);
    if (s && s.name === row.name && s.version === row.version && s.source === row.source
      && Number.isInteger(row.score) && row.score >= 0) scores.set(s.skill_id, row);
  }
  return scores;
}

// 长名称里的短名称不算再次点名。保留未生效和其他项目的名称，避免误用相似的内置技能。
function namedSkills(skills: readonly TrialSkill[], title: string) {
  let text = title.trim().toLowerCase();
  if (!text) return [];
  const names = new Set(skills.map(s => s.name.trim().toLowerCase()));
  const hits: string[] = [];
  for (const name of [...names].sort((a, b) => b.length - a.length)) {
    if (!name || !text.includes(name)) continue;
    hits.push(name);
    if (hits.length > 1) break;
    text = text.split(name).join("\0");
  }
  return hits;
}

export function selectSkill(skills: readonly TrialSkill[], d: Draft, match?: TrialSkillMatch): Selection {
  if (d.preference_invalid || (d.preference && (!d.skill_id || d.preference.project !== d.options.project.trim()))) {
    return {error: preferenceMessage, displayName: "偏好已失效"};
  }
  const visible = visibleSkills(skills, d.options.project);
  if (d.skill_id) {
    const skill = visible.find(s => s.skill_id === d.skill_id);
    if (!skill) return {error: unavailable};
    if (d.skill_version && d.skill_version !== skill.version) {
      return {displayName: "版本已变", error: `原选 v${d.skill_version}，当前为 v${skill.version}。请重新选择技能。`};
    }
    if (d.skill_pin !== skillPin(skill) || (d.skill_digest !== undefined && d.skill_digest !== skill.digest)) {
      return {displayName: "生效信息已变", error: "技能内容或生效回执已变化，请重新选择技能。"};
    }
    return {skill};
  }

  const names = namedSkills(skills, d.title);
  if (names.length > 1) return {error: ambiguous};
  if (names.length) {
    const exact = visible.filter(s => s.name.trim().toLowerCase() === names[0]);
    if (!exact.length) return {error: unavailable};
    return exact.length === 1 ? {skill: exact[0]} : duplicate(exact[0].name);
  }

  const kind = inferKind(d.files, d.title);
  if (!kind) return {};
  const choices = visible.filter(s => s.kind === kind);
  if (!choices.length) return {error: unavailable};
  const unique = (skill: TrialSkill): Selection =>
    visible.some(s => s !== skill && s.name === skill.name) ? duplicate(skill.name) : {skill};
  if (choices.length === 1) return unique(choices[0]);
  if (choices.every(s => s.name === choices[0].name)) return duplicate(choices[0].name);

  const builtin = choices.find(s => s.source === "builtin");
  if (!d.title.trim()) return builtin ? unique(builtin) : {error: ambiguous};
  if (!match) return {needsMatch: true, displayName: builtin?.name};

  // 宿主会返回全部授权候选（包括零分）。目录在匹配过程中改变时不可改选剩余的低分项。
  const scores = currentScores(visible, match);
  if (choices.some(s => !scores.has(s.skill_id))) return {error: "技能列表已变化，请重新选择技能。"};
  const highest = Math.max(...choices.map(s => scores.get(s.skill_id)!.score));
  const best = choices.filter(s => scores.get(s.skill_id)!.score === highest);
  if (highest <= 0 || best.length !== 1) return {error: ambiguous};
  const skill = best[0];
  return scores.get(skill.skill_id)!.name_conflict ? duplicate(skill.name) : unique(skill);
}
