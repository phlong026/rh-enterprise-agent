# Mac 内部试用版

## 安装和第一次试用

使用 Apple 芯片 Mac 和可信渠道提供的 `Ronghe-Trial-macos-arm64.dmg`。请在下载目录运行以下命令，并把结果与交付人另行提供的摘要核对。若没有可信摘要或结果不一致，请暂停安装。

```sh
shasum -a 256 Ronghe-Trial-macos-arm64.dmg
```

本版应用使用本机临时签名，未使用 Developer ID 分发签名，镜像未做 Apple 公证。系统可能阻止下载的副本启动。[Apple 的应用安全说明](https://support.apple.com/zh-cn/102445)介绍了相关机制。如受限制，请交由管理员审核或等待合规签名包，保留系统保护设置。

1. 若用过旧版，先在「账号与设置」的「数据与版本」记下工作目录。退出所有副本并完整备份该目录。首次启动可能进行[数据库升级](storage-v5.md)。
2. 双击 DMG，阅读「请先阅读.txt」。将「荣赫企业Agent」拖到 Applications，或复制到自己的新试用目录。遇到同名应用时保留旧版，另选空目录。推出映像，再打开刚复制的应用。
3. 从「新任务」打开「试用样例」，选择「收款对账」，核对两份示例表格后提交。检查净差为负 80 元。先试合成样例，不要直接提交客户资料。
4. 需要体验技能时，从「本地技能」切换到个人技能，点「试用随包技能」，选「项目周报」。核对步骤，确认安装并启用，点「选用」，载入同名试用样例。预览共六页，核对实际完成率 74% 和两张现场照片。
5. 逐项核对检查清单，确认后选择「保存到本机成果目录」和「确认另存」。在回执中点「核对成果」，应显示「成果与原回执匹配」。

无需自行安装 Node.js、Python 或开发工具即可运行桌面应用。包内有合成材料和办公运行时，基础业务可离线运行。[本机模型](local-model-test.md)、[企业配套服务](enterprise-kit.md)及账号需另行准备，镜像不含权重和企业凭据。

退出应用后只移除试用副本即可卸载。工作目录及已另存的文件会保留。同一用户的多个版本共用工作数据。回退时保留新数据，并按[恢复说明](storage-v5.md)从升级前的完整备份恢复，避免不同版本同时操作原库。

## 构建与独立复验

下列步骤供开发和验收人员使用。请从本项目仓库根目录运行，使用现有 Apple 芯片构建环境、可读的本机签名服务、Python 3.9 及以上版本、Apple 命令行工具和支持硬链接的本地目录。使用本项目现有依赖生成应用后再封装，脚本不联网安装依赖。

```sh
pnpm desktop:build
work="$(mktemp -d)"
python3 -I -B scripts/macos/package_trial.py build \
  --app "apps/desktop/src-tauri/target/release/bundle/macos/荣赫企业Agent.app" \
  --output "$work/交付" --install-dir "$work/试装"
```

[封装脚本](../../scripts/macos/package_trial.py)复用[安装包校验器](../../scripts/check-installed/check_installed.py)的文件白名单和运行时清单，并校验程序标识、主程序和内置 Node 架构、可执行权限及严格签名。脚本只适用于这个项目的临时签名版。正式分发另需遵循 [Apple 的打包说明](https://developer.apple.com/documentation/xcode/packaging-mac-software-for-distribution)。

- 输出目录包含 `Ronghe-Trial-macos-arm64.dmg`、同名的 `.dmg.sha256` 和 `.dmg.json`。JSON 记录镜像哈希、应用版本、架构、签名类型和每个随包文件的 SHA-256。临时签名和相邻的校验文件只用于完整性核对。
- 试装目录必须为**全新路径**，请与镜像目录并列放置。构建和独立复验均拒绝同一目录、任一方向的嵌套路径及指向上述位置的链接。脚本保留已有包、摘要、报告和试装目录，拒绝将副本写入 Applications 或现有应用包内。
- 输出镜像、摘要和报告时，若某一步创建硬链接失败，脚本尝试撤回本次已经创建且文件身份、大小和修改时间仍一致的链接。其他资料、替换过的文件与试装副本均保留。若回滚报错或进程被强行终止，请检查输出目录，勿分发不完整的包。重试时另选新的试装路径。
- 每次复验都会运行 `hdiutil verify`，在专用目录只读挂载，检查说明和安装链接，再用 `ditto` 复制。脚本不打开 Finder 窗口，不启动应用，不强制卸载磁盘。它只卸载本次专用挂载，随后重新核验副本。

同一终端中可重新试装。请保留 DMG 原名和相邻的 `.sha256`，先人工核对可信摘要。最后一条命令单独验证[禁网运行与重启](offline-test.md)。

```sh
python3 -I -B scripts/macos/package_trial.py verify \
  --dmg "$work/交付/Ronghe-Trial-macos-arm64.dmg" \
  --install-dir "$work/独立复验" > "$work/核对.json"
cmp "$work/交付/Ronghe-Trial-macos-arm64.dmg.json" "$work/核对.json"
python3 -B scripts/check-installed/check_installed.py \
  "$work/独立复验/荣赫企业Agent.app" \
  --deny-network --require-workflow --out "$work/禁网核验"
```

用以下命令单独执行[便携回归测试](../../scripts/macos/test_package_trial.py)。该组测试使用模拟挂载，实际安装仍需在 Mac 上运行以上流程。

```sh
python3 -B -m unittest discover -s scripts/macos -p 'test_package_trial.py'
```
