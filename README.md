# RIFT

RIFT 在终端求解 MPS 格式的线性规划（LP）和混合整数线性规划（MILP）。原生求解器和 Codex 并行搜索，控制器使用 MIPLIB Solution Checker 核验可行解、汇总上下界，并保存事件日志。

**Baseline** 是独立运行的原生求解器。**Adaptive** 是 Codex 求解路线，可以读取 Baseline 的日志并向控制器提交候选解和界。**Observer** 只负责向你汇报进展。

Adaptive 使用 Codex 原生 Goal 跨轮推进求解。Controller 会将冲突反馈发送给 Adaptive 的当前轮次，并在结案时通知 Adaptive 停止。时间上限和用户取消由 Controller 统一处理。

[安装](#安装) · [第一次求解](#第一次求解) · [默认配置](#默认配置) · [批处理与结果](#批处理与结果) · [安装其他求解器](#安装其他求解器) · [从源码构建](#从源码构建) · [故障排查](#故障排查)

## 安装

### 1. 解压 RIFT

先用 `uname -m` 确认架构。以下发行包面向 Apple Silicon 上的 macOS 15 及以上版本，以及 Ubuntu 24.04 x86-64。

| 平台 | `uname -m` | 压缩包 |
| --- | --- | --- |
| macOS Apple Silicon | `arm64` | `rift-v0.1.0-aarch64-apple-darwin.tar.gz` |
| GNU/Linux x86-64 | `x86_64` | `rift-v0.1.0-x86_64-unknown-linux-gnu.tar.gz` |

从本地构建的 `dist/` 取包，或在 GitHub 仓库的 **Actions → Native build and tests → 成功的运行 → Artifacts** 下载对应架构的产物。若下载到 ZIP，先解压出里面的 `.tar.gz`。只有源码时，先按[从源码构建](#从源码构建)生成压缩包。[GitHub 构建产物下载说明](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/download-workflow-artifacts)

在压缩包所在目录执行以下命令。Linux 将第一行的 `rift_target` 改为 `x86_64-unknown-linux-gnu`。

```sh
rift_target=aarch64-apple-darwin
rift_release="rift-v0.1.0-$rift_target"
mkdir -p "$HOME/.local/opt"
tar -xzf "$rift_release.tar.gz" -C "$HOME/.local/opt"
export PATH="$HOME/.local/opt/$rift_release/bin:$PATH"
rift --version
```

应看到 `rift 0.1.0`。请保留整个解压目录。发行包包含 RIFT、MIPLIB Solution Checker、四个 Worker、提示词和协议文件。

### 2. 初始化运行依赖

先安装 **uv 0.13.12** 并将它加入 `PATH`。可以运行 `uv --version` 检查版本。[`uv 0.13.12` 下载](https://github.com/astral-sh/uv/releases/tag/0.13.12)

运行 `rift` 或 `rift setup`。RIFT 会检查本机的 uv 0.13.12、优先探测本机已安装的求解器，并列出缺失的必需项。可选求解器用方向键和空格选择，按 `Y` 确认下载，按 `Esc` 取消。下载使用系统的 Bash、curl、tar 和 SHA-256 工具，校验通过后才写入缓存。

Adaptive 始终使用 RIFT 管理的 Python 环境和锁定的包。按 `P` 可查看需要下载的 Python 包名和版本。

```sh
rift
# 批处理时明确批准下载，并选中缺失的 SCIP
rift setup --with scip --yes
```

`rift solve` 会在下载当次求解缺失的依赖前确认。单独运行 `rift verify` 时只检查 GMP，`rift login` 只检查 Codex CLI。批处理可对这些命令传 `--yes`。版本、下载地址和 SHA-256 都记录在发行包的 [dependencies.json](dependencies.json) 中。下载支持标准的 `HTTPS_PROXY` 环境变量。

下载保存在 RIFT 数据目录的 `dependencies/` 下，按平台和版本锁存放。macOS 默认数据目录为 `~/Library/Application Support/rift`，Linux 默认使用 `${XDG_DATA_HOME:-$HOME/.local/share}/rift`。可用 `RIFT_DATA_DIR` 覆盖，也可通过 `rift doctor` 查看实际路径。已有准确版本的 Codex 可通过 `RIFT_CODEX_PATH` 指定绝对路径。

### 3. 登录和检查

有浏览器的机器执行 `rift login`，按提示完成 ChatGPT 登录。SSH 或无浏览器的服务器执行 `rift login --device-auth`，用另一台设备打开终端显示的链接并输入一次性验证码。设备登录需要先在个人账户安全设置或工作区权限中启用。[Codex 登录说明](https://developers.openai.com/codex/auth#login-on-headless-devices)

使用 API Key 时，先通过环境变量提供 `OPENAI_API_KEY`，再执行 `rift login --with-api-key`。RIFT 将登录信息保存在自己的数据目录中。已有登录时，`rift login` 会直接报告成功。首次交互式求解可以提示登录，批处理前请先完成登录。

```sh
rift doctor
rift backends
```

检查 `Authentication` 是否显示 `authenticated`，以及 `Checker` 和 `highs` 是否显示版本。尚未安装的求解器会显示 `unavailable`，安装方法见[安装其他求解器](#安装其他求解器)。`rift doctor` 会把诊断结果逐项列出，请以各行状态为准。

Linux 上 RIFT 会把各路线绑到各自的 CPU 核，有可写 cgroup 时再加 CPU 配额，见 [Linux CPU 限制](#linux-cpu-限制)。

## 第一次求解

在一个新目录里复制下面的示例。模型要求整数 `X` 和二元变量 `Y` 满足 `X + Y ≥ 3`，其中 `X` 最大为 2。最优解是 `X=2`、`Y=1`，目标 `X + 2Y` 的最小值为 **4**。

```sh
cat > first.mps <<'MPS'
NAME FIRST
ROWS
 N COST
 G DEMAND
COLUMNS
 X COST 1 DEMAND 1
 Y COST 2 DEMAND 1
RHS
 RHS1 DEMAND 3
BOUNDS
 LI BND X 0
 UI BND X 2
 BV BND Y
ENDATA
MPS

rift solve first.mps --backend highs --time-limit 60 --threads 2 --no-tui \
  --format json --output first-result.json
```

输出和 `first-result.json` 中应有 `status: "optimal"`、`primal_bound: 4.0`、`dual_bound: 4.0` 和 `relative_gap: 0.0`。这个小模型通常很快解完。Observer 默认在任务持续到第 7 秒时启动。

### 使用自己的模型

将 `problem.mps` 换成你从建模工具导出的 `.mps` 或 `.mps.gz` 文件。两种格式均可直接读取。

```sh
rift solve problem.mps --time-limit 600 --threads 4 --theme dark --language zh
```

终端界面的总览页把 Baseline 和 Adaptive 两条路线左右并排：

- 顶部的差距标尺显示当前原始界、对偶界和相对 gap，以对数刻度向目标收拢，并标出各个界来自哪条路线、信任等级和距今多久。
- 两张路线卡片显示状态、各自的上下界（★ 表示该值是当前全局最优），Baseline 卡片显示最新求解器日志，Adaptive 卡片显示 Agent 最近的一段表述和声明的接受、拒绝、撤销计数。
- 下方左侧是 Observer 汇报，最新一条完整显示。Observer 负责总结两条路线的进展，包括 Agent 执行的命令及其结果。右侧是收敛图和只列出关键事件的时间线。

求解结束后界面保留最终状态，结果已经写入会话目录，按 `q` 退出。

`--theme` 支持 `auto`、`dark`、`light`。`auto` 会询问终端背景色，无法判断时使用深色。`--language` 同时设置界面语言和 Observer 汇报语言，`zh` 显示中文，其他值显示英文。

| 按键 | 作用 |
| --- | --- |
| `1`–`4`、`Tab` | 切换总览、Observer 汇报、Baseline 日志和完整时间线 |
| `Esc` | 返回总览 |
| `↑` / `↓`、`PgUp` / `PgDn`、`Home` / `End`、`f` | 滚动当前内容、切换跟随最新内容 |
| `t`、`?` | 切换浅色或深色、显示帮助 |
| `q` 或 `Ctrl+C` | 求解中取消求解并保留已记录结果，结束后退出界面 |

`rift problem.mps` 是 `rift solve problem.mps` 的简写。用 `rift solve --help` 查看全部参数。

## 批处理与结果

### 无界面运行

```sh
mkdir -p results

rift solve problem.mps --agent-backends baseline-only --no-observer \
  --time-limit 600 --relative-gap 0.001 --threads 4 \
  --no-tui --format json --output results/run.json

rift solve problem.mps --no-tui --format jsonl \
  > results/progress.jsonl
```

`--format json` 在标准输出打印最终结果，`--output` 额外保存一份 JSON。`--format jsonl` 实时输出单行 JSON 事件，正常结束时最后一条的 `type` 为 `session_finished`，其中 `result` 是最终结果。慢速或中断的读者可能收到截断的实时流，会话目录中仍会写入完整日志和结果。自动化脚本应读取 `status` 判断结论，退出码 `0` 也涵盖 `gap_limit`、`time_limit` 等退出状态。

| 结果字段 | 含义 |
| --- | --- |
| `status` | 整个会话的终止状态，例如 `optimal`、`infeasible`、`gap_limit`、`time_limit` |
| `primal_bound` | 已核验的最佳可行解目标值 |
| `dual_bound`、`relative_gap` | 当前全局界和相对差距，未知或不可用的值用 `null` 表示，可查看 `gap.kind` |
| `primal_source`、`dual_source`、`termination.trust` | 解、界和终止结论的来源及信任等级 |
| `primal_trust` | 经 MIPLIB 容差核验的可行解标为 `miplib_verified` |
| `solution_artifact` | 最佳可行解相对于会话目录的路径，找到可行解时为 `artifacts/solutions/best.sol` |
| `statistics.adaptive_tokens`、`statistics.observer_tokens` | Adaptive 和 Observer 各自上报的输入与输出 token 总数 |

RIFT 使用 2026 Land-Doig MIP Competition 发布的 MIPLIB 2017 Checker 修正版。Checker 用 GMP 重算原 MPS 的目标值，并按竞赛标准核验变量界、行约束和整数性，线性容差为 `1e-6`，整数性容差为 `1e-5`。对偶界、不可行性和最优性声明沿用 Controller 的信任规则。[竞赛 Checker 和容差](https://www.mixedinteger.org/2026/competition/#solution-checker)

### 找到会话并核验解

每次运行写入 `<数据目录>/runs/<session_id>/`。文本模式结尾会打印 `result.json` 的完整路径，JSON 结果里有 `session_id`。默认目录如下。

| 平台 | 数据目录 | 配置文件 |
| --- | --- | --- |
| macOS | `~/Library/Application Support/rift` | `~/Library/Application Support/rift/config.toml` |
| Linux | `~/.local/share/rift` | `~/.config/rift/config.toml` |

Linux 设置了 `XDG_DATA_HOME` 或 `XDG_CONFIG_HOME` 时会使用对应目录。需要自定义时，设置 `RIFT_DATA_DIR`（含登录信息和会话）或者 `RIFT_CONFIG_FILE`（TOML 文件）。使用新的数据目录时，请用同一个 `RIFT_DATA_DIR` 设置执行登录和求解。

接着上面的 `first.mps` 示例，可以核验最佳解并查看控制器事件。以下查找命令需要 Python 3。

```sh
rift_run_id=$(python3 -c 'import json; print(json.load(open("first-result.json"))["session_id"])')
case "$(uname -s)" in
  Darwin) rift_default_data="$HOME/Library/Application Support/rift" ;;
  Linux)  rift_default_data="${XDG_DATA_HOME:-$HOME/.local/share}/rift" ;;
esac
rift_session="${RIFT_DATA_DIR:-$rift_default_data}/runs/$rift_run_id"

rift verify "$rift_session/input/model.mps" "$rift_session/artifacts/solutions/best.sol"
less "$rift_session/events.jsonl"
```

`verify` 应返回 `accepted: true`、`trust: "miplib_verified"` 和 `objective: 4.0`。MIPLIB SOL 以 `=obj= 4` 为首行，随后写 `X 2` 和 `Y 1`，每个变量占一行。省略的变量取零。

`manifest.json` 记录 Worker 和求解器库的 BLAKE3 哈希，以及已初始化的 Agent 环境。`config.toml` 保存本次生效配置，`events.jsonl` 保存控制器事件，`result.json` 保存最终结果，`input/model.mps` 或 `input/model.mps.gz` 是该次求解的原模型副本。

## 配置

### 默认配置

下面是 RIFT 的内置配置。可以将这份 TOML 作为自定义配置的起点。

```toml
[solver]
backend = "highs"
time_limit = 3600.0      # 秒
relative_gap = 0.0001    # 0.01%

[adaptive]
effort = "high"
backends = "open"
network = "off"

[observer]
enabled = true
effort = "low"
start_delay_seconds = 7
min_interval_seconds = 15
max_interval_seconds = 60

[ui]
theme = "auto"
language = "auto"
refresh_hz = 10
enabled = true
```

运行时默认值还包括以下几项。

| 项目 | 默认行为 |
| --- | --- |
| CPU `threads` | Baseline 求解器线程数，默认为可用并行度的一半，至少为 1。Adaptive 获得同样数量的核。 |
| Codex 模型 | Adaptive 使用 Codex 默认模型。Observer 从可用列表优先选 `nano`，其次 `mini`，再选默认模型或列表中的其他模型。 |
| CPU 限制 | macOS 不做限制，只把线程数传给求解器。Linux 见 [Linux CPU 限制](#linux-cpu-限制)。 |
| 输出与语言 | 默认为 `--format text`，交互终端会显示 TUI。Observer 的 `language = "auto"` 随终端区域设置选择中文或英文。 |

以上 `[adaptive]` 设置决定 Agent 的工具权限。用下面两条命令可以分别查看内置默认值和当前加载的设置。

```sh
RIFT_CONFIG_FILE=/dev/null rift config show
rift config show
```

### 常用参数

| 参数 | 用途 |
| --- | --- |
| `--backend highs` | 选择 Baseline 后端，支持 `highs`、`scip`、`gurobi`、`copt` |
| `--time-limit 600` | 总时限，单位为秒，包含模型准备和可行解核验 |
| `--relative-gap 0.001` | 当相对 gap 达到目标时结束，`0.001` 表示 0.1% |
| `--threads 4` | Baseline 线程数，Adaptive 获得同样数量的核 |
| `--no-observer`、`--no-tui` | 关闭进展汇报 Agent、关闭交互界面 |
| `--model`、`--effort` | 选择 Adaptive 使用的 Codex 模型和推理强度，Observer 对应 `--observer-model`、`--observer-effort` |

在新目录中执行 `rift config show > rift.toml` 可以生成一份当前设置，按需编辑后 `export RIFT_CONFIG_FILE="$PWD/rift.toml"`。优先级从低到高为内置默认值、TOML、命令行选项。

### Agent 工具与联网

| `--agent-backends` | Agent 可用求解工具 |
| --- | --- |
| `baseline-only` | 仅所选 Baseline 后端和通用计算工具 |
| `open`（默认） | 已安装、获准的开源后端和库 |
| `all` | 所有已安装、获授权的后端 |

也可传逗号分隔的名单，如 `highs,scip`。`--network off`（默认）关闭 Agent 工具的公网访问和 Web Search，`--network on` 开启这两项。两种模式均使用求解期间只读的 Python 环境。Codex 调用模型服务仍需要网络，任务上下文和 Agent 的工具输出可能包含模型数据。

> [!IMPORTANT]
> SciPy 和 OR-Tools 的 wheel 包含原生求解引擎。包内接口由提示词约束，实验记录将这类限制标为 `advisory`。macOS 上按完整路径启动名单外的独立程序仍可能成功，在线会话也会标记为 `advisory`。

当策略允许 `highs` 时，RIFT 会在 Adaptive 工作区放置一份可写的 HiGHS 1.16.0 源码，Adaptive 可以原地修改、编译并用于实验。编译需要主机的 C/C++ 工具链和 CMake。Baseline 使用已锁定的 HiGHS 共享库。

Adaptive 使用标准 CPython 3.13.18 和本机的 uv 0.13.12。RIFT 在求解开始前校验并离线安装 [`uv.lock`](uv.lock) 中选定的平台 wheel，环境在求解时只读。使用 `python` 或 `uv run --no-sync` 运行脚本，使用 `uv pip list` 查看实际包版本。Adaptive wheel 支持 macOS 15+ ARM64 和 Linux x86-64（glibc 2.28+）。

环境包含 NumPy、SciPy、Numba、NetworkX、SymPy、gmpy2、OR-Tools、Z3、Pandas 及其锁定依赖，共 20 个包。允许 `highs` 时另装 `highspy==1.16.0`。`open` 还允许包内的 `scipy-highs`、`cp-sat`、`ortools-scip` 和 `z3`。自定义后端名单可分别选择这些引擎。原生 SCIP 命令行使用 10.1.0。

### Linux CPU 限制

macOS 不限制资源，RIFT 只把 `--threads` 传给求解器。Linux 上 RIFT 用 `sched_setaffinity` 把 Baseline 绑到 `--threads` 个核，把 Adaptive 和 Observer 绑到另外同样数量的核，子进程继承这一绑定。父进程退出时，子进程会被内核结束。

如果 cgroup v2 可写，RIFT 还会为每次求解创建一个子 cgroup，写入 `cpu.max`，配额为两条路线的核数之和，并把整个求解进程放进去。默认使用当前进程所在的 cgroup，也可以用 `RIFT_CGROUP_ROOT` 指定。没有写权限时 RIFT 不报错，只保留核绑定。`rift doctor` 的 `cgroup` 一行显示所用路径以及能否写入。

普通 SSH 登录会话的 cgroup 通常不可写。使用 systemd 254 或更新版本时，可以创建一个获得委派的临时会话。第一段启动一个新 shell，第二段在该 shell 内设置子树并求解。[systemd 资源委派](https://www.freedesktop.org/software/systemd/man/latest/systemd.resource-control.html#Delegate=)

```sh
systemd-run --user --pty --collect --same-dir --setenv="PATH=$PATH" \
  --property=Delegate=yes --property=DelegateSubgroup=launcher bash
```

```sh
rift_leaf=$(awk -F: '$1 == 0 {print $3}' /proc/self/cgroup)
export RIFT_CGROUP_ROOT="/sys/fs/cgroup${rift_leaf%/launcher}"
rift doctor
rift solve problem.mps --threads 4
```

如果使用了自定义数据路径或 SDK 环境变量，也在这个 shell 里设置它们。退出 shell 即结束该临时会话。

## 安装其他求解器

初始化会列出尚未安装的 SCIP、Gurobi 和 COPT。`rift setup --with scip,gurobi,copt` 可预先选中其中一项或多项。直接选择 Baseline 后端或在 `--agent-backends` 中明确列出求解器时，RIFT 会在下载缺失项前确认。`open` 和 `all` 策略会使用已安装且符合各自规则的可选求解器。

| 后端 | 唯一支持版本 | 下载来源与许可 |
| --- | --- | --- |
| HiGHS | 1.16.0 | [HiGHS](https://github.com/ERGO-Code/HiGHS/releases/tag/v1.16.0) · [Homebrew 共享库](https://formulae.brew.sh/formula/highs) |
| SCIP | 10.1.0 | [SCIP](https://github.com/scipopt/scip/releases/tag/v10.1.0) |
| Gurobi | 14.0.0 | [Gurobi](https://support.gurobi.com/hc/en-us/articles/360048138771-Gurobi-release-and-support-history) · [许可配置](https://support.gurobi.com/hc/en-us/articles/360013417211-Where-do-I-place-the-Gurobi-license-file-gurobi-lic) |
| COPT | 8.0.7 | [COPT](https://github.com/COPT-Public/COPT-Release) · [许可配置](https://guide.coap.online/copt/en-doc/install.html#setting-up-license) |

RIFT 优先使用明确指定的共享库，然后检查厂商的安装目录、`PATH` 对应的安装前缀、Homebrew 和系统库目录，最后使用 RIFT 缓存。可用 `RIFT_HIGHS_LIBRARY`、`RIFT_SCIP_LIBRARY`、`RIFT_GUROBI_LIBRARY` 或 `RIFT_COPT_LIBRARY` 指定绝对库路径。Worker 会检查精确版本。Gurobi 和 COPT 使用厂商许可，可用 `rift backends` 检查求解可用性。

```sh
rift solve first.mps --backend scip
```

## 从源码构建

构建发行包需要 Rust 1.96.0、C/C++ 工具链、GMP 和 zlib 开发头文件、Python 3。仓库的 `rust-toolchain.toml` 会选择 Rust 版本。[Rustup 安装](https://rustup.rs/)

- macOS 使用 Command Line Tools 和 `brew install gmp`。
- Ubuntu 24.04 使用 `sudo apt install build-essential python3 libgmp-dev zlib1g-dev`。

在仓库根目录运行。

```sh
bash scripts/package.sh
```

脚本编译 RIFT、MIPLIB Solution Checker 和四个 Worker，生成协议 Schema，并将压缩包写入 `dist/`。发布包的运行依赖由首次启动下载。

## 故障排查

| 现象 | 处理 |
| --- | --- |
| `rift: command not found` | 确认解压目录中的 `bin/` 已加入当前 shell 的 `PATH`。 |
| Codex 版本不符或找不到 | 用 `rift setup` 安装锁定版本。若设置了 `RIFT_CODEX_PATH`，检查它是否指向 Codex CLI 0.172.0。 |
| `AUTH_REQUIRED` | 用求解时相同的 `RIFT_DATA_DIR` 设置执行 `rift login`。SSH 上可用 `rift login --device-auth`。 |
| 找不到 uv 或版本不符 | 确认 `uv --version` 显示 `0.13.12`，再运行 `rift setup`。 |
| `rift-worker-… is unavailable` 或加载库失败 | 运行 `rift setup --with <求解器>` 后用 `rift backends` 查看状态。Gurobi 和 COPT 需要厂商许可。 |
| `create adaptive Python environment`、`bwrap: loopback: Failed RTM_NEWADDR` | 检查主机是否允许 Codex/Bubblewrap 创建所需的用户和网络命名空间。受限主机可使用符合要求的 Linux 虚拟机。 |
| `rift-solchecker` 启动或加载失败 | 确认 `rift-solchecker` 与 `rift` 位于同一个 `bin/`，并用 `rift setup` 安装 GMP。可用 `rift doctor` 查看 Checker 状态。 |

报告问题时，可附 `rift --version`、`rift doctor` 的相关行、系统架构、实际命令和一份可公开的最小 MPS。分享日志前请检查模型内容及凭据。

## 开发与测试

运行集成测试需要在 `PATH` 中提供 uv 0.13.12。

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features
```

用安装好的包检查原生 HiGHS Worker，将目录变量改成实际解压后的 `bin/` 绝对路径。要测试其他已安装后端，可以修改 `RIFT_TEST_BACKENDS`，并为商业求解器配置许可。

```sh
RIFT_TEST_BACKENDS=highs RIFT_WORKER_DIR=/absolute/path/to/rift/bin \
  cargo test --locked -p rift --test native -- --ignored --nocapture
```

MIPLIB 2017 回归测试需要解压后的 `benchmark.zip` 和对应的 `benchmark-v2.test`，用于解析官方基准集的 240 个实例。[MIPLIB 数据下载](https://miplib.zib.de/download.html)

```sh
RIFT_MIPLIB_DIR=/absolute/path/to/instances \
RIFT_MIPLIB_SET=/absolute/path/to/benchmark-v2.test \
  cargo test --release --locked -p rift-core --test miplib -- --ignored
```

`rift-core` 包含 MIPLIB Checker、Rust 封装和控制器，`rift-workers` 是各求解器的原生适配层，`rift` 包含命令行、Codex 会话和终端界面。[v0.1 设计文档](https://chatgpt.com/s/t_6b0d6d7c89ec8191873505749c57e566)

## 许可

RIFT 当前保留所有权利。第三方组件各自适用其许可证，详情见随发行包提供的 `THIRD_PARTY_NOTICES`。[RIFT 许可证](LICENSE)
