import {describe, expect, it} from "vitest";
import {selectSkill, skillPin, withSkill} from "./skillSelection";
import type {TrialSkill, TrialSkillMatch} from "./skillRuntime";
import {blankDraft, type Attachment} from "./trial";

const local = {skill_id:"base", name:"项目周报", kind:"weekly", state:"active",
  version:"1", source:"builtin", description:"汇总项目进度"} as TrialSkill;
const lake = {...local, skill_id:"lake", name:"月湖巡查周报", source:"personal"} as TrialSkill;
const draft = (title: string, project = "", skill_id = "") => {
  const d = blankDraft();
  d.title = title;
  d.options.project = project;
  d.skill_id = skill_id;
  return d;
};
const rank = (a: number, b: number): TrialSkillMatch => ({
  candidates: [{...local, score:a, name_conflict:false}, {...lake, score:b, name_conflict:false}],
  notice:null, local_only:true
});

describe("技能选择规则", () => {
  it("选择、改选和取消只修改技能绑定，原草稿和其他字段不变", () => {
    const version = {...lake, activation_id:"r1", digest:"personal-digest"};
    const builtin = {...local, activation_id:"", digest:"compiled-digest"};
    const original = {...draft("下周计划", "月湖"), useModel:true};
    const selected = withSkill(original, version);
    expect(selected).toMatchObject({skill_id:lake.skill_id, skill_pin:"r1", skill_version:"1", skill_digest:version.digest});
    expect(selectSkill([version], selected).skill).toBe(version);
    expect(original.skill_id).toBe("");
    expect(skillPin(builtin)).toBe(builtin.digest);
    const other = withSkill(selected, builtin);
    expect(other).toMatchObject({skill_id:local.skill_id, skill_pin:builtin.digest, skill_digest:builtin.digest});
    expect(withSkill(other, undefined)).toEqual(original);
  });

  it.each(["version", "digest", "activation_id"] as const)("相同技能的 %s 改变后拒绝自动套用，手动重选可继续", field => {
    const before = {...lake, activation_id:"prior", digest:"original"};
    const after = {...before, [field]:"changed"};
    const selected = withSkill(draft("请按之前确认的流程"), before);
    const decision = selectSkill([local, after], selected, rank(0, 100));
    expect(decision.skill).toBeUndefined();
    expect(decision.error).toContain("重新选择");
    expect(selectSkill([local, after], withSkill(selected, after)).skill).toBe(after);
    expect(selectSkill([local, after], draft(lake.name)).skill).toBe(after);
  });

  it("只匹配本项目的生效版本，允许忽略同编号的旧版", () => {
    const listed = [{...lake, state:"standby", version:"0"} as TrialSkill, {...lake, project:"月湖"}, local];
    expect(selectSkill(listed, draft(lake.name, " 月湖 ")).skill?.version).toBe("1");
    expect(selectSkill(listed, draft(lake.name, "西山")).error).toContain("选择");
    expect(selectSkill(listed, draft("周报", "西山", lake.skill_id)).error).toContain("选择");
    expect(selectSkill(listed, draft("周报", "西山")).skill).toBe(local);
  });

  it.each(["installed", "pending_activation", "standby", "disabled", "quarantined"] as const)(
    "状态为 %s 的点名技能不可执行，也不能改走内置", state => {
      const listed = [local, {...lake, state}];
      expect(selectSkill(listed, draft(lake.name)).error).toContain("选择");
      expect(selectSkill(listed, draft("周报", "", lake.skill_id)).error).toContain("选择");
    }
  );

  it("关闭内置后，只剩一个个人技能时可按材料或任务类型使用", () => {
    const skills = [{...local, state:"disabled"} as TrialSkill, lake];
    expect(selectSkill(skills, draft("本周进度")).skill).toBe(lake);
    const d = draft("");
    d.files = [{name:"进度.csv"}, {name:"照片.jpg"}] as Attachment[];
    expect(selectSkill(skills, d).skill).toBe(lake);
    expect(selectSkill([local, lake], d).skill).toBe(local);
    expect(selectSkill(skills, draft("记录一个想法"))).toEqual({});
  });

  it("相同名称只可明确指定来源，不受模型及顺序影响", () => {
    const same = {...lake, name:local.name};
    expect(selectSkill([local, same], draft("进度")).error).toContain("同名");
    expect(selectSkill([same, local], draft(local.name)).error).toContain("同名");
    expect(selectSkill([local, same], {...draft("", "", same.skill_id), useModel:true}).skill).toBe(same);
  });

  it("标题包含更长的完整名称按长名称执行，分别点名两项则要求选择", () => {
    const nested = {...lake, name:"月湖项目周报"};
    expect(selectSkill([local, nested], draft("请按月湖项目周报整理")).skill).toBe(nested);
    expect(selectSkill([local, nested], draft("月湖项目周报和项目周报")).error).toContain("选择");
    expect(selectSkill([local, lake], draft("月湖巡查周报和项目周报")).error).toContain("选择");
  });

  it("没有明确点名时，仅采用同类技能中的唯一正分，其他类型高分不改变文件用途", () => {
    const d = draft("巡查进度");
    const unrelated = {...lake, skill_id:"other", name:"巡查会议", kind:"minutes"} as TrialSkill;
    const match = rank(12, 36);
    match.candidates.unshift({...unrelated, score:80, name_conflict:false});
    const skills = [local, lake, unrelated];
    expect(selectSkill(skills, d).needsMatch).toBe(true);
    expect(selectSkill(skills, d, match).skill).toBe(lake);
    expect(selectSkill([local, lake], d, rank(12, 12)).error).toContain("选择");
    expect(selectSkill([local, lake], d, rank(0, 0)).error).toContain("选择");
    const conflict = rank(12, 36);
    conflict.candidates[1].name_conflict = true;
    expect(selectSkill([local, lake], d, conflict).error).toContain("同名");
  });

  it("不采信旧版本、遗漏的候选和非本地结果", () => {
    const d = draft("巡查进度");
    const old = rank(12, 60);
    old.candidates[1].version = "0";
    for (const match of [old, {...rank(12, 60), local_only:false}, {...rank(12, 60), candidates:[]}]) {
      const selected = selectSkill([local, lake], d, match);
      expect(selected.error).toContain("选择");
      expect(selected.skill).toBeUndefined();
    }
  });
});
