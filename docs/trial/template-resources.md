# 个人技能的只读周报母版

在[技能中心](skills.md)里从本地导入 ZIP，核对根许可、每个资源的权利声明和页面设置，再分别确认安装和申请生效。母版只在本机为工程周报的指定页面填入标题和补充说明。用户填写的内容优先，母版的参考正文不进入预览、模型请求或执行计划。

支持的格式是受限 UTF-8 文本。试用版不导入二进制 PPTX 母版，不执行宏、命令或脚本，不引用远端素材，也不下载字体或依赖。个人包的声明只能用于个人本机只读，不能代替企业签名、实际权属审查或客户分发许可。

## 一份可核对的合成样例

将以下三个文件放在同一 ZIP 里，可额外套一层目录。授权信息仅为合成测试内容，不能用于其他资源。先看 `SKILL.md`。

```text
---
id: sample-field-weekly
name: 工程周报复核
description: 核对项目周报第 5 页
version: 1.0.0
kind: weekly
license: 内部合成样例
master: templates/proprietary/周报.master.txt
---
请在预览中逐页核对后另存。
```

将下面一行保存到 `templates/proprietary/周报.master.txt`。使用 UTF-8，不含 BOM 和行末换行，示例恰为 137 字节。编辑或换行后应重新登记实际字节数与摘要。

```json
{"format":"ronghe-weekly-v1","pages":[{"page":5,"title":"现场措施","note":"核对施工现场。"}],"reference":"内部合成样例"}
```

将下面的独立清单保存到 ZIP 根目录的 `resources.json`。

```json
{
  "version": 1,
  "resources": [{
    "path": "templates/proprietary/周报.master.txt",
    "bytes": 137,
    "sha256": "sha256:0626232145f27b365ed2f54277dade40ea02618f3d761e47781aef626d228674",
    "owner": "合成样例组",
    "license": "限本机内部功能验收",
    "scope": "personal-readonly",
    "distribution": "internal-only",
    "evidence": "RH-SAMPLE-02"
  }]
}
```

选择项目周报样例生成草稿，第 5 页应出现“现场措施”和“核对施工现场。”。修改草稿中对应文字后重新生成，应保留手动编辑。

## 校验范围

- 个人技能可以在声明头另加 `project: 云栖庭院`。仅接受准确项目名，最多 80 个字符，拒绝通配符、控制字符及混淆空白。旧包省略该字段即可。
- 母版只适用于 `weekly`。每页需有 `page`、`title`、`note`，页码 1 至 6，标题最多 24 字、说明最多 64 字，均为单行，至少填一项。可选 `reference` 只保留在原包。版式转换为已有的 `set_slide` 步骤，与正文声明合计最多 8 步，同页不得重复配置。
- 每个母版、素材最多 6 MiB，上传最多 16 MiB，解包最多 100 MiB、500 项。清单最多 256 KiB。包中的母版、专有目录、附加模板及素材需要逐项许可。旧式显式引用的小备注和普通参考说明可沿用根许可，每文件不超过 64 KiB。备注的字数限制仍适用。
- 一旦提供清单，就必须精确覆盖除根声明和清单之外的全部文件。相对路径、实际字节数和 SHA-256 必须一致。每项需单独记录归属、许可、使用范围、分发权和证据编号。分发权 `internal-only` 表示限内部使用，`granted` 仅记录导入者的声明。两者均不会使应用自动分发文件。
- 衍生资源使用 `derived_from` 引用同包原始资源的准确路径。原件缺失、授权无效、循环引用、衍生物扩大分发范围、未知字段、目录越界及链接均会导致整包拒绝。实际许可和衍生关系需由提供者据实核对。
- 重复安装、申请生效、调用和另存确认会复核磁盘副本。安装后尚未生效的新版不会自动接管任务。候选损坏时保留原有有效版。已生效资源被替换时隔离该版本，原回执和另存票据失效。恢复经过核对的原包后重新申请生效，或用新版本重新导入并审批。

## 本机复验

在仓库根目录运行下列离线测试。使用临时主体目录和合成资源，无需启动模型。

```sh
cargo test --locked --offline --manifest-path apps/desktop/src-tauri/Cargo.toml --lib v2_02_ -- --nocapture
cargo test --locked --offline --manifest-path apps/desktop/src-tauri/Cargo.toml --lib v2_03_
cargo test --locked --offline --manifest-path apps/desktop/src-tauri/Cargo.toml --lib v2_05_ -- --nocapture
```

| 用例 | 核对内容 |
| --- | --- |
| V2-02 | 真实 6,291,456 字节周报母版逐字节保留，输出资源摘要、整包摘要和归档摘要。缺失、超限 1 字节、内容损坏及候选落盘后被替换均不得影响旧版。 |
| V2-03 | 根许可 MIT 和专有模板分别核对。缺许可或衍生关系不合规时，不安装任何资源。另需检查构建清单和实际试用包。 |
| V2-05 | 真实周报生成后批准另存。保留主声明和许可清单，只替换母版。校验失败，旧票据不可重放，三份原件不变，目标文件未写入。 |

## 随包资源核对

[构建脚本](../../scripts/build-trial.mjs)只列入五个试用技能文件。真实 6 MiB 测试母版在临时目录生成，个人安装目录不参与构建。下列只读脚本检查实际构建资源、清单和仓库文件是否逐字节一致，同时核对两个 ZIP 内的文件清单和试用声明。它只检查随包技能，不能证明第三方依赖、客户模板、字体或商用分发已取得授权。

在仓库根目录将 `runtime` 的路径作为脚本的第一个参数传入。macOS 对应应用的 `Contents/Resources/runtime`，Windows 对应安装目录内的 `runtime`。使用 Python 3.9 或更新版本，保留断言。

```python
from pathlib import Path
import hashlib,json,zipfile,sys
root=Path(sys.argv[1]); dest=root/'samples/trial-skills'
source=Path('samples/trial-skills')
inventory={'minutes/SKILL.md','recon/SKILL.md','weekly-v1/SKILL.md','weekly-v2.zip','needs-adaptation.zip'}
declared=json.loads((root/'manifest.json').read_bytes())['files']
assert inventory=={file.relative_to(dest).as_posix() for file in dest.rglob('*') if file.is_file()}
assert inventory=={path.removeprefix('samples/trial-skills/') for path in declared if path.startswith('samples/trial-skills/')}
for name in sorted(inventory):
    data=(dest/name).read_bytes()
    assert data==(source/name).read_bytes()
    digest=hashlib.sha256(data).hexdigest()
    assert digest==declared['samples/trial-skills/'+name]
    if name.endswith('.zip'):
        with zipfile.ZipFile(dest/name) as z:
            files=[name[:-4]+'/SKILL.md']
            if name=='weekly-v2.zip':
                files+=['weekly-v2/references/readme.md','weekly-v2/templates/review.txt']
            assert sorted(z.namelist())==sorted(files)
            for file in files:
                assert z.read(file)==(source/file).read_bytes()
            data=z.read(files[0])
    assert 'license: 荣赫试用样例，仅限内部测试' in data.decode('utf-8')
    print(name,digest)
print('internal_only=5 unlisted=0 mixed_in_personal_resources=0')
```
