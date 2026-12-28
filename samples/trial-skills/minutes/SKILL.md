---
id: minutes-check
name: 项目例会纪要
version: 1.0.0
kind: minutes
description: 从会议记录中提取结论及行动项
title: 项目例会纪要（待确认）
note: 责任人和截止日期请参会人复核。
license: 荣赫试用样例，仅限内部测试
---
只使用用户选择的会议记录，不自动发送。

```ronghe-workflow
[
  {"tool":"check_owners"},
  {"tool":"add_checklist","text":"请逐项确认责任人和截止日期。"}
]
```
