---
id: finance-check
name: 收款差异复核
version: 1.0.0
kind: recon
description: 对照本次选定的流水和台账，生成差异清单
title: 收款复核工作表
note: 本表仅作复核依据，差异请逐笔核对后处理。
license: 荣赫试用样例，仅限内部测试
---
此技能不会执行付款、报销或记账。

```ronghe-workflow
[
  {"tool":"require_columns","source":1,"columns":["日期","单据号","金额"]},
  {"tool":"require_columns","source":2,"columns":["日期","单据号","金额"]},
  {"tool":"check_variance","limit_cents":5000},
  {"tool":"add_checklist","text":"请核实每笔差异的收款凭证。"}
]
```
