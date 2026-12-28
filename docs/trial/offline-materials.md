# 离线素材整理

[整理脚本](../../scripts/prepare-offline-bundle.sh)供交付人员核对授权材料，只生成独立的素材目录和 `SHA256SUMS`。生成桌面试用包请使用[现行构建脚本](../../scripts/build-trial.mjs)，安装操作分别参见 [Windows](windows.md) 和 [Mac](macos.md)。

## 准备材料

请用已配备 Bash 和 Node.js 24 的 Mac 或 Linux 电脑，在仓库根目录运行。先由有权人员核实来源、目标平台、分发许可和企业公钥，向当前终端提供下列环境变量。路径请指向真实目录和独立的普通文件，避开链接。

| 环境变量 | 材料与约束 |
| --- | --- |
| `BUNDLED_NODE_PATH` | 对应目标平台的非空 Node 程序。整理时只复制，绝不启动该指定程序。用于执行整理脚本的 Node 来自当前终端。 |
| `BUNDLED_FONTS_DIR` | 单独准备已获准使用的中文字体目录。支持 TTF、TTC、OTF、OTC、WOFF、WOFF2。可保留名为 LICENSE、NOTICE、OFL 或 COPYRIGHT 的许可文件，无扩展名、TXT 或 Markdown 均可。遇到无关资料会停止。 |
| `TRUSTED_PUBKEY_FILE` | 已从独立可信渠道核对的企业公钥文件，内容为 64 位小写十六进制字符。请勿提供私钥、签名口令或凭据。 |

## 生成与核对

将最后一个参数替换为位于样例和字体目录之外的新目录或空目录。已有非空目录保持原样。参数省略时使用仓库根目录下的 `dist-offline`。请勿将整理结果加入版本库。

```sh
bash scripts/prepare-offline-bundle.sh "../离线素材 试验"
(cd "../离线素材 试验" && shasum -a 256 -c SHA256SUMS)
```

使用 Linux 时也可在输出目录执行 `sha256sum -c SHA256SUMS`。检查 `runtime`、`agent-host`、`fonts`、`trust` 和 `samples`。样例严格复用试用构建的 19 个文件，仓库下其他附件和展开的示例工程不会复制。材料文件名可以带空格，不支持换行或反斜杠。

程序在前置核对通过后才开始复制，复读源文件和副本摘要，最后单独创建清单。如复制中途出错，请保留现场并换新目录重试，避免分发未完成的目录。此过程不校验字体内容、目标平台可执行性、签名信任或授权归属。正式安装、业务处理、隔离授权和禁网重启需按[安装复验](offline-test.md)与[隔离设备登记](isolated.md)另行检查。

在临时合成文件上回归可运行 `node --test scripts/offline-materials.test.mjs scripts/build-trial.test.mjs`。测试占位文件仅用于检查目录、拒绝条件和摘要格式。
