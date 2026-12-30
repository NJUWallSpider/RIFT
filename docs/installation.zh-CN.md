# 安装、升级和卸载 RIFT

[English](installation.md) · [Windows 使用 WSL 2](windows.zh-CN.md) · [求解配置](configuration.md) · [常见问题](#常见问题)

适用于 Apple Silicon 上的 macOS 15 及以上版本、x86-64 的 Ubuntu 24.04 和 WSL 2 中的 Ubuntu。安装只影响当前用户，无需 `sudo`。请在 Bash 或 Zsh 中操作。

## 安装

已经解压了 **0.7.0**，或者已经准备好 [源码编译环境](#从源码编译) 时，在含有 `install.sh` 的目录运行一次即可。

```bash
source ./install.sh
```

安装完成后，当前终端和新开的终端都能找到 `rift`。可以离开安装目录，也可以移走解压文件。用以下命令检查安装并离线回放一例真实求解。

```bash
cd ~
command -v rift
rift --version
rift demo --language zh
```

第一条检查应指向 `~/.local/opt/rift/bin/rift`。回放不需要登录、下载求解依赖或消耗推理额度。按 **空格** 暂停，按 **← / →** 切换事件，按 **5** 查看证明，按 **Q** 退出。

### 使用本地安装包

在存放安装包和配套 `SHA256SUMS` 的目录中，按平台选择一组命令。请确认校验通过后再安装。[下载 v0.7.0 安装包及校验文件](https://github.com/NJUWallSpider/RIFT/releases/tag/v0.7.0)。

**macOS · Apple Silicon**

```bash
pkg=rift-v0.7.0-aarch64-apple-darwin
grep -F "  $pkg.tar.gz" SHA256SUMS | shasum -a 256 -c - &&
  tar -xzf "$pkg.tar.gz" && cd "$pkg" && source ./install.sh
```

**Ubuntu · x86-64，包括 WSL 2**

```bash
pkg=rift-v0.7.0-x86_64-unknown-linux-gnu
grep -F "  $pkg.tar.gz" SHA256SUMS | sha256sum -c - &&
  tar -xzf "$pkg.tar.gz" && cd "$pkg" && source ./install.sh
```

### 从源码编译

准备 [Rustup](https://rust-lang.org/tools/install/)、Python 3、Git 和 C/C++ 编译工具。首次编译会下载仓库指定的 Rust 工具链和依赖。

- macOS 缺少命令行工具时运行 `xcode-select --install`，用 `brew install gmp` 安装 GMP。
- Ubuntu 先运行 `sudo apt update`，再运行 `sudo apt install -y build-essential git curl ca-certificates python3 libgmp-dev zlib1g-dev bubblewrap`。

```bash
git clone https://github.com/NJUWallSpider/RIFT.git
cd RIFT
source ./install.sh
```

## 第一次求解

在 macOS 上确保可以运行 Git。在 Ubuntu 上，若使用预编译包，先运行 `sudo apt update` 和 `sudo apt install -y git curl ca-certificates bubblewrap`。新版 Lean 项目首次安装约占 2–2.3 GB，工具链另占约 3.3 GB。还需为 Python、求解器和下载临时文件预留空间。若管理员另行安装了 Bubblewrap，可将 `RIFT_BWRAP` 设为该程序的绝对路径。

RIFT 默认预装 [20 个入口模块](../lean/mathlib-roots)及其依赖，在固定版本下共 873 个 Mathlib 模块。已有完整安装可以继续使用。建议精确导入，例如 `import Mathlib.Tactic.Linarith`。导入整个 `Mathlib` 或 `Mathlib.Tactic` 可能触发数千个模块的构建。

Adaptive 使用 `lean` 编译或提交模型绑定时，RIFT 会在求解预算内从固定版本的本地源码离线补编缺少的模块，后续求解共享这些产物。仪表盘会区分排队等锁和实际构建。两者都计入预算，日志在运行目录的 `tools/imports.log`。

保存主结果后，RIFT 先输出文字或 JSON，或尝试发送 JSONL 的终局事件，再为待处理的模块联网回填缓存。回填提示写到标准错误，子进程的超时上限为 120 秒。脚本若等到文件末尾或进程退出才处理数据，仍会等到维护结束。运行前设置 `RIFT_MATHLIB_POSTFETCH=0` 可跳过回填。取消的运行会跳过回填。中断维护不改变求解结论和退出码。

在仪表盘中，最小化看下界，最大化看上界。可行解是否已检查、Agent 报告是否已获证明，两项分开显示。证明目标就绪后开始计算等待时间，提交后改为显示复核耗时。按 **5** 查看绑定、目标、依赖、诊断和完整路径。界面每次刷新每个文件最多读取 128 KiB，跳过积压或过长的内容时会提示去第 5 页找完整日志。关闭 Observer 后仍能查看这些信息。Token 来自服务实际报告，未收到可用计量时显示横线或“未知”。保存文件里的零计数不能用来判断费用。

求解时按 **Q**，再按 **Enter** 停止，按 **Esc** 继续。等待确认时照常求解，自然结束会自动关闭确认框。**Ctrl+C** 和 SIGTERM 仍直接请求停止。保存期间重复按键不会再次取消。Lean 证明验收成功或确认取消后，终端会自动回到摘要。其他已保存的结果可以按 **Q** 退出查看。

> [!IMPORTANT]
> 实际求解会使用远端推理服务，可能消耗账户额度。模型内容和工具输出可能进入远端上下文。请只使用获准处理的数据。[工具权限](configuration.md#tool-permissions-and-remote-inference)

在任意目录运行以下命令，按提示确认下载和登录。内置算例的最优目标值为 **4**。

```bash
rift start --language zh
```

RIFT 优先使用本机 `>=0.11.23,<0.15.0` 的稳定版 `uv`，找不到兼容版本时会提示下载专用副本。首次安装中断后可重新运行 `rift start`。SSH 或 WSL 2 可用 `rift start --device-auth` 在浏览器完成登录。

在自己的模型目录中，将 `model.mps` 换成实际文件名。相对路径从当前目录解析，也可以给出带引号的绝对路径。

```bash
rift solve model.mps --time-limit 300
rift solve "/path/to/My model.mps.gz" --format json --output result.json
```

首次运行也可用 `rift start model.mps` 直接求解自己的模型。要分步操作，可依次运行 `rift setup`、`rift login` 和 `rift doctor`，再用 `rift solve`。

## 本地预检

```bash
rift start "My model.mps.gz" --time-limit 300 --plan --language zh
rift doctor --language zh
rift doctor --strict --format json
```

`--plan` 与实际启动共用配置和下载清单。它只检查路径和本地组件，不解析模型、不下载、不登录、不创建运行目录。去掉 `--plan` 后再按提示确认下载。`--yes` 仅批准下载。等待确认期间若缓存变化，新增下载会再次请求确认。中断后重跑原命令可以复用已完成的组件。

预检区分求解 Worker 和 Adaptive 工具。`--no-baseline` 关闭基线，默认工具策略仍允许 Adaptive 调用 HiGHS 命令行。`start --no-verify` 跳过 Lean 准备，允许未证明的全局主张参与终止，仅适合对照实验。`setup` 始终准备默认的核验环境。

`doctor` 按配置检查 Worker、MIPLIB 检查器、Python、Codex、本地登录、Lean 工具链、导出器、RIFT 库与 Mathlib 入口。Linux 上只读检查 CPU 和 cgroup 条件，实际启动时才强制执行资源限制。本地就绪无法保证远端服务、账户额度或商业许可证可用。缺少可选的商业求解器不影响默认配置。

普通检查正常输出报告时返回 0。`--strict` 在配置无效或必需检查失败时返回 1，参数错误返回 2。JSON 第 1 版包含 `schema_version`、`platform`、`ready` 与 `checks`。脚本应读取检查项的 `id`、`required` 和 `status`（`ready`、`unavailable`、`invalid`）。`detail` 是诊断，`remedy` 给出修复建议或为空。

## 运行记录与存储

RIFT 在求解期间为求解器、Agent 和核验器保留同一份只读输入快照。核验结束后，默认清理快照、绑定比较时生成的线性数据，以及本次运行临时复制的程序和 Lean 库编译文件。原始文件不变。`input/model.meta.json` 记录模型名、BLAKE3 摘要、文件大小、目标信息和矩阵规模。复核候选解时，请使用原始 MPS 文件。

需要归档算例和完整列信息时，使用 `rift solve model.mps --keep-input` 或 `rift start model.mps.gz --keep-input`。也可以在配置文件的 `[solver]` 下设置 `keep_input = true`。

默认运行目录在 macOS 上是 `~/Library/Application Support/rift/runs/`，在 Linux 上是 `~/.local/share/rift/runs/`。结果、解、日志、Agent 工作区、证明和求解器记录都会保留，其中可能包含模型数据。强制终止进程可能留下临时文件。

用相同的 `RIFT_DATA_DIR` 就能在新终端读取已有记录。把下方 `76938b23` 换成列表里的短 ID。也可以用完整 UUID、至少 4 个字符的唯一前缀或 `./saved-run` 这样的目录路径。

```bash
rift runs list --limit 10 --language zh
rift runs show 76938b23 --language zh
rift runs show 76938b23 --format json > copy.json
rift verify "My model.mps.gz" --run 76938b23
```

列表只读取清单和结果等小文件。按 UTC 启动时间排序，旧记录标出结果修改时间。没有结果的目录，按启动或目录修改时间排序。进程持有运行锁时显示“运行中”，缺少结果且未持锁时显示“记录不完整”。损坏或不支持的条目会给出诊断。查看历史不会重新执行 Agent、求解器或证明，也无需登录。

`runs list --format json` 返回第 1 版清单，包含 `runs` 数组。`state` 表示记录状态，`status` 表示求解结论。`timestamp_ms` 以 Unix 毫秒计，来源见 `timestamp_source`。`runs show ID --format json` 直接输出原始 v3 或 v4 结果字节。重定向时请用新文件，避免覆盖原件。

`verify MODEL --run ID` 先核对原始模型和解的 BLAKE3 摘要，再用 MIPLIB 对同一份字节复核可行性与目标值。压缩文件重新打包可能改变摘要。使用 `--keep-input` 时，详情页会给出带归档输入路径的命令。已有普通解文件也可直接运行 `rift verify MODEL SOL`。核验可行解不会重新证明最优性。

`rift storage` 只读统计当前数据目录中的下载、工具和运行证据。在源码目录运行 `rift storage --source .` 还会统计 `target/`、`lean/.lake/`、`dist/` 与 `reports/`。可加 `--format json`。按文件逻辑大小计数，跳过软链接，同一硬链接文件只计算一次。不会清理或修改任何记录。

## 结果速查

| 看到的字段 | 可以得出的结论 |
| --- | --- |
| `status = time_limit` | 已到时限。进程可以返回 0。单看退出码无法判断是否有解或达标 |
| `primal_trust = miplib_verified` | 候选解通过 MIPLIB 检查，目标值见 `primal_bound`。用 `verify` 可复核 |
| `dual_trust = agent_reported` | 全局界来自 Agent 报告。即使 `relative_gap` 是 0，也不能按已证达标统计 |
| `termination.trust = solver_reported` | 终止依据来自原生求解器，适用该求解器的容差 |
| `termination.trust = lean_replayed` | 控制器采纳了核验过的证明。还应查看绑定、证明目标、原生公理和求解器前提 |
| `no_verify = true` | 对照模式，可因未证明的报告终止。结合 `termination.trust` 判断实际来源 |
| `schema_version = 4` | `--no-baseline` 关闭了基线。默认双路线继续使用 v3 |

在解压目录或源码目录运行以下示例。目标参数是比例，0.0001 表示 0.01%。分析自己的数据时，按 `manifest.json` 的 `controller.relative_gap_limit` 分组，再给出对应目标。

```bash
python3 examples/read-results.py --target-gap 0.0001 examples/results/*.json
```

[标准库示例](../examples/read-results.py)逐行输出结论。三份脱敏样本均超时，其中两份已有目标值为 4 的可行解，一份同时存在未证明的零间隙。三份的 `target_met` 都是 `false`。脚本用于读取可信的历史记录。它不执行求解、证明核验或身份认证。[结果格式与依据](result-semantics.md#batch-analysis)

## 升级

等正在运行的求解结束后，在新版本的解压目录或更新后的源码目录执行以下命令。无需先卸载。

```bash
source ./install.sh
rift --version
```

安装器更新命令、四个求解器工作进程和候选解检查器。下次使用 `rift start` 时会检查运行依赖。

## 卸载

在任意目录运行以下命令。若同时希望退出账户，请先运行 `rift logout`。

```bash
rift uninstall
```

卸载只移除本安装器管理的程序和写入的 PATH 配置，保留登录状态、配置、依赖缓存、求解记录和用户文件。重新打开终端后用 `type -a rift` 检查。如果还有其他版本，终端可能会重新找到它们。旧版手动安装的文件或软链接需按原安装方式管理。

## 常见问题

| 现象 | 处理方式 |
| --- | --- |
| 提示下载需要确认 | 在终端核对 `start --plan` 后运行 `start`，批处理可加 `--yes`。这不会替你登录 |
| `AUTH_REQUIRED` | 使用同一 `RIFT_DATA_DIR` 运行 `rift login`。SSH 或 WSL 可用 `rift login --device-auth` |
| 缺少 Python、Lean 或 Mathlib | 检查可用空间后运行 `rift setup`。若下载中断，保留缓存并重试 |
| Linux 无法使用 Bubblewrap | 确认包已安装并允许创建用户命名空间。受管主机请联系管理员 |
| 内存上限或非对称线程检查失败 | 使用默认线程并取消显式内存上限，或按[资源配置](configuration.md#cpu-and-memory-limits)委派 cgroup v2 |
| 找不到模型或输出路径 | 用引号包住含空格路径，先创建输出目录。WSL 下使用 Linux 路径 |

- **安装位置**为 `~/.local/opt/rift/bin`。Zsh 使用 `~/.zshrc`，设置了绝对路径 `ZDOTDIR` 时使用该目录下的 `.zshrc`。Bash 使用 `~/.bashrc` 和已有的登录配置，缺省为 `~/.profile`。重复安装不会反复追加同一段配置。
- **手动管理 PATH** 时运行 `bash ./install.sh --no-modify-path`，然后在所用 Shell 中自行将安装目录加入 PATH。手动添加的配置也由用户自行移除。
- **当前终端找不到命令** 时，若使用了 `bash ./install.sh`，请新开终端或执行 `export PATH="$HOME/.local/opt/rift/bin:$PATH"`。用 `type -a rift` 检查其他版本。
- **首次单独运行 `rift verify`** 可能需要确认下载 GMP。使用脚本批量核验前，可先在终端运行 `rift setup`。
- **无法启动求解** 时先运行 `rift doctor`。若缺少运行依赖，运行 `rift setup`。若缺少登录，运行 `rift login`。更多问题见[英文排查表](installation.md#troubleshooting)。
