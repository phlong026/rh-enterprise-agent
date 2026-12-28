# 已配对设备离线、隔离设备签发与撤权介质

本说明适用于[企业试用服务](enterprise.md)和[独立企业配套包](enterprise-kit.md)的 `trial` 模式。服务只在本机回环地址监听。员工可在已配对的在线设备上转离线。管理员可凭已登记并启用的设备信息，为未联网的目标设备单独签发隔离介质。演示模式、停用的成员和设备均无法获得离线授权。

## 管理员与员工如何操作

1. 管理员登录[本机管理台](http://127.0.0.1:8787/admin/)，在“岗位与技能”设置离线分钟。范围为 0 至 30。设置 0 会禁止该岗位新申请离线授权。保存岗位后，在线设备需重新配对。
2. 员工在已配对、仍在线的设备上主动申请离线。成功后，当前在线令牌失效。离线时限以岗位时长和该令牌剩余有效期中较短的一项为准。例如岗位允许 15 分钟，在线登录还剩 4 分钟，这次离线最多 4 分钟。恢复在线需重新配对。
3. 需要提前收回权限时，管理员先停用相应账号或设备，或修改岗位、技能策略。回到“成员与设备”，在“离线设备撤权”点“生成撤权介质”。核对企业标识、最低有效序号和截止时间后，点“复制撤权介质”。剪贴板不可用时，可手动复制已选中的内容。
4. 通过受信渠道将介质交给相应离线设备导入。该介质适用于同一企业和签名身份下的所有设备。设备应使用配对时固定的企业公钥验证签名，并拒绝序号低于介质所示最低有效序号的离线授权。未导入的离线设备无法实时收到变更，原授权仍可能持续到租期结束。
5. 管理员在“操作记录”核对“设备转为离线授权”和“签发撤权介质”。面板在到期、收起、切换管理模块、刷新或退出时清空。复制到系统剪贴板的内容需另行清理。

**生成介质不会修改策略，也不会单独导致撤权。** 介质只传达签发时的企业最低有效序号，有效期为 30 分钟。若签发后又发生变更，请刷新管理台并重新生成。旧介质不能恢复已失效的授权。离线期间不可使用已作废的在线令牌获取技能、调用企业模型或查单。

## 隔离设备首次使用

1. 管理员在“成员与设备”建立成员与指定设备的绑定，启用账号及设备。核对岗位、离线分钟、技能版本和试投范围。在“试投与离线”点“复制企业公钥”，先通过独立可信渠道把 64 位签名公钥交给目标设备核对。目标设备无需先连上企业服务。
2. 从目标设备取得本次登记 JSON，严格包含 `tenant_id`、`subject`、`device_id`、`challenge`。前三个编号各为 1 至 100 位字母、数字、短横线或下划线。挑战码为目标设备本次生成的 64 位小写十六进制字符串。请单独核实登记来源和设备归属。服务端能校验格式和已登记身份，无法仅凭挑战码证明实物设备身份。
3. 在“试投与离线”切换到设备所在页。粘贴登记 JSON 并点“核对登记”。页面列出获准且工具齐全的技能、实际版本和来源。逐项勾选本次需要的技能，点“签发并下载介质 JSON”。没有默认勾选，改变登记、切页或刷新将清除原选择。签发时若策略与当前页面不一致，刷新后重新核对。
4. 将 `kit.json` 只交付给登记的设备。请再次核对先前独立交付的企业签名公钥。文件内不含公钥、在线令牌或管理员凭据。该文件含成员和设备标识、签名授权和所选技能包，不能当作脱敏诊断对外提供。
5. 目标设备应当核对本次挑战、身份、受信公钥、授权时限、最低策略序号以及全部签名。规则处理按签发时刻起算，最长 30 分钟。不下发模型、项目资料库、记忆、调度工具、网络调用或其他外部动作。需要提前停用时，执行上文的策略变更和撤权介质导入。

## 接口与签名

三个接口均要求 `POST`、`Content-Type: application/json`、`Authorization: Bearer …`，且不接受查询参数。员工转离线和管理员生成撤权介质使用空对象 `{}`，隔离设备签发只允许下述四个字段。签名沿用实例的 Ed25519 私钥，签名输入是下列模板替换后的 UTF-8 字节，无换行。签名输出为 128 位小写十六进制字符串，时间字段均为 Unix 毫秒。字段顺序只适用于签名模板，JSON 对象按字段名读取。

### 员工领取离线授权

`POST /v1/auth/offline` 使用已配对的员工令牌。服务重新核对账号、设备、岗位、当前策略序号和技能目录。成功响应严格包含 `tenant_id`、`subject`、`device_id`、`issued_at`、`policy`、`signature`。其中 `policy` 完整保留现有签名岗位策略。设备须同时验证外层和内层签名，核对原配对身份、时间和已知最低有效序号。

```text
rh-offline-v1|{tenant_id}|{subject}|{device_id}|{issued_at}|{policy.signature}
```

同一实例串行处理授权请求，签发成功后消费本次在线令牌。再次使用该令牌返回 401。账号或设备已撤权、岗位未开放离线、策略序号过时、演示模式会返回 403。无效参数返回 400。若签发时连接中断，服务可能已经消费令牌。请核对审计并重新配对，避免把超时当作尚未执行。

### 管理员生成撤权介质

`POST /v1/admin/revocation-media` 需要管理员令牌。响应严格包含 `tenant_id`、`revocation_seq`、`issued_at`、`expires_at`、`signature`。序号直接读取独立流水账中的当前值。该接口只新增审计记录，不递增序号，不改变账号、权限或已有会话。员工令牌或演示管理员无法使用该接口。

```text
rh-revocation-v1|{tenant_id}|{revocation_seq}|{issued_at}|{expires_at}
```

服务不会将在线令牌、配对码、签名内容或离线授权正文写入审计。事件 `auth.offline` 只记录设备标识摘要，`admin.revocation_media` 只记录签发时的策略序号。请保留原有企业身份及两份数据库，不要通过更换密钥、回滚序号或修改时钟延长授权。

### 管理员签发隔离设备介质

`POST /v1/admin/offline-kit` 需要持久试用管理员令牌。正文严格为 `subject`、`device_id`、`challenge`、`skills`。管理台先核对登记中的企业编号，服务端根据当前实例确定企业。必须明确选择 1 至 3 个不重复的技能，范围限于岗位已获准且未暂停的 `s-weekly`、`s-minutes`、`s-recon`。工程岗位最多两项，财务岗位最多一项。必须具备 `validate_office_result`，周报和收款核对还需 `inspect_table_header`。缺少权限、无效绑定、离线时长为 0 均拒绝签发。审计 `admin.offline_kit` 仅记录设备摘要。

响应严格为 `edition`、`mode`、`challenge`、`grant`、`revocation`、`packages`、`signature`。正文最多 96 KiB。版本为 `air_gapped`，模式为 `rules_only`。授权和撤权对象沿用上节签名及同一签发时间、策略序号。授权仅含所选技能及岗位已批准的两种规则工具子集。每个包采用企业下载接口的原始格式，按 `entry.skill_id` 升序排列且不重复，版本按设备、成员、企业的顺序取值。

外层签名中的 `bindings` 为依次将每个包的 `entry.signature` 和 `pack_signature` 用英文冒号连接，再以英文逗号连接各包，结尾没有分隔符。

```text
rh-isolated-kit-v1|air_gapped|rules_only|{challenge}|{grant.signature}|{revocation.signature}|{bindings}
```

## 复验和回退

在仓库根目录用现有 Node.js 24 运行以下命令。测试只监听临时回环端口，使用自动清理的 SQLite 临时库、合成成员及临时签名身份，覆盖并发、账号与设备撤权、零分钟、失效令牌、签名核验、截止时间、介质权限、重启和审计。

```sh
node --test --test-name-pattern=T42 services/enterprise-server/test/trial.test.mjs services/enterprise-server/test/server.test.mjs apps/admin-web/app.test.js scripts/enterprise-kit/isolated-fixture.test.mjs
```

仓库中的[合成签发脚本](../../scripts/enterprise-kit/isolated-fixture.mjs)只用于隔离验收，未放入企业配套包。请提供一份合成设备登记文件和全新的绝对输出目录。例如在已有父目录下执行以下命令。

```sh
node scripts/enterprise-kit/isolated-fixture.mjs --registration /absolute/path/registration.json --output /absolute/path/new-fixture --role engineering
```

将岗位改为 `finance` 可测试收款核对。脚本使用全新的临时签名身份、合成管理员和临时数据库。工程样例明确选周报与纪要，财务样例明确选收款核对。输出只有 `kit.json`、`public-key.txt` 和另行停用该设备后生成的 `revocation.json`。脚本不会覆盖已有目录。每次签发都使用新公钥，因此不能用于已登记其他企业公钥的设备。自动验收可运行 `node scripts/verify-isolated.mjs`。真实试用须使用管理台及独立的可信公钥交付渠道，按[客户端登记与导入说明](isolated.md)操作。

停用功能时，先将相关岗位离线分钟设为 0，再签发新序号介质交由离线设备导入，或等待全部现有租期结束。签发不会保存离线包正文。按成员或设备试投版本依赖[第 3 版数据结构](../../services/enterprise-server/deploy/trial-v3.sql)。恢复旧版服务程序前应保留当前数据库和企业签名配置。单独通过本项测试不能证明桌面真实断网、重启恢复、时钟异常处理或隔离硬件验收已经完成，另见[离线试验范围](offline-test.md)。

实现沿用 [Node.js Ed25519 签名接口](https://nodejs.org/docs/latest-v24.x/api/crypto.html#cryptosignalgorithm-data-key-callback)和 [SQLite 事务约定](https://www.sqlite.org/lang_transaction.html)。剪贴板写入按[浏览器权限约束](https://developer.mozilla.org/en-US/docs/Web/API/Clipboard/writeText)提供手动复制。
