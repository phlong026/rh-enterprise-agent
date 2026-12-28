---
id: site-weekly
name: 项目周报
description: 汇总项目进展，在备注中加入现场复核要求
version: 2.0.0
kind: weekly
title: 项目周报（现场复核版）
template: templates/review.txt
requires: office
license: 荣赫试用样例，仅限内部测试
---
本包用于测试升级和回退。参考文件只留在本机。

```ronghe-workflow
[
  {"tool":"require_columns","source":1,"columns":["分项","权重","本期完成率"]},
  {"tool":"require_photos","count":2},
  {"tool":"check_progress","lag_pp":5},
  {"tool":"set_slide","page":5,"title":"纠偏安排","note":"请记录预计完成时间与现场复查人。"},
  {"tool":"add_checklist","text":"请逐项核对纠偏措施、负责人和完成时间。"}
]
```
