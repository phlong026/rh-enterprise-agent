---
id: site-weekly
name: 项目周报
description: 汇总示例工地的计划、实绩和待确认事项
version: 1.0.0
kind: weekly
title: 项目周报（工程试用）
note: 请项目负责人核实本周进度和下周计划。
license: 荣赫试用样例，仅限内部测试
---
这是合成技能。以用户选择的进度表为输入，生成办公草稿。

```ronghe-workflow
[
  {"tool":"require_columns","source":1,"columns":["分项","权重","本期完成率"]},
  {"tool":"require_photos","count":2},
  {"tool":"check_progress","lag_pp":3},
  {"tool":"set_slide","page":5,"title":"现场复核","note":"请核实计划偏差，并记录纠偏责任人。"},
  {"tool":"add_checklist","text":"逐项核对现场照片与本期施工分项。"}
]
```
