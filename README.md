# RIFT

RIFT 在终端求解 MPS 格式的线性规划（LP）和混合整数线性规划（MILP）。原生求解器和 Codex 并行搜索，控制器独立核验可行解、汇总上下界，并保存可重放的事件日志。

**Baseline** 是独立运行的原生求解器。**Adaptive** 是 Codex 求解路线，可以读取 Baseline 的日志并向控制器提交候选解和界。**Observer** 只负责向你汇报进展。

Adaptive 每次求解只发起一轮 Codex 任务，控制器可在该轮内发送冲突反馈。如果 Codex 提前结束，Baseline 可以继续求解，直到控制器结案。

[安装](#安装) · [第一次求解](#第一次求解) · [默认配置](#默认配置) · [批处理与结果](#批处理与结果) · [安装其他求解器](#安装其他求解器) · [从源码构建](#从源码构建) · [故障排查](#故障排查)

## 安装

### 1. 解压 RIFT

先用 `uname -m` 确认架构。RIFT v0.1 的原生 CI 目标是 macOS 15 和 Ubuntu 24.04。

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

应看到 `rift 0.1.0`。整个解压目录就是安装目录，请一起保留 `bin/`、`lib/` 和 `share/`。包内含 HiGHS 1.15.1、HiGHS Worker、uv 和离线 Python 包，日常使用无需 Rust 或额外安装 HiGHS。Adaptive 使用 `/usr/bin/python3` 创建环境，macOS 可通过 `xcode-select --install` 安装对应工具，Ubuntu 可安装 `python3`。

### 2. 安装 Codex CLI

RIFT v0.1 固定使用 **Codex CLI 0.172.0**。已有这个版本可以跳过安装。以下命令将它装在当前用户目录，需先有 Node.js 和 `npm`。[Node.js 安装](https://nodejs.org/en/download)

```sh
npm install --prefix "$HOME/.local/share/rift-codex" --no-audit --no-fund @openai/codex@0.172.0
export PATH="$HOME/.local/share/rift-codex/node_modules/.bin:$PATH"
codex --version
```

应看到 `codex-cli 0.172.0`。要让新终端也能找到这两个程序，把两个安装目录的实际 `bin` 路径加入 shell 启动文件，在 Zsh 通常是 `~/.zshrc`，在 Bash 通常是 `~/.bashrc`。也可用 `RIFT_CODEX_PATH` 指定 Codex 可执行文件的绝对路径。

### 3. 登录和检查

有浏览器的机器执行 `rift login`，按提示完成 ChatGPT 登录。SSH 或无浏览器的服务器执行 `rift login --device-auth`，用另一台设备打开终端显示的链接并输入一次性验证码。设备登录需要先在个人账户安全设置或工作区权限中启用。[Codex 登录说明](https://developers.openai.com/codex/auth#login-on-headless-devices)

使用 API Key 时，先通过环境变量提供 `OPENAI_API_KEY`，再执行 `rift login --with-api-key`。RIFT 将登录信息保存在自己的数据目录中。首次交互式求解可以提示登录，批处理前请先完成登录。

```sh
rift doctor
rift backends
```

检查 `Authentication` 是否显示 `authenticated`、`highs` 是否显示版本、`Filesystem` 和 `Network` 是否显示沙箱可用。默认包里的 SCIP、Gurobi 和 COPT 会显示 `unavailable`，配置方法见[安装其他求解器](#安装其他求解器)。`rift doctor` 会把诊断结果逐项列出，请以各行状态为准。

Linux 默认需要获准使用 cgroup v2。下面的入门命令明确选择 `best-effort`，可在没有预先委派 cgroup 的环境中测试。要启用内核资源上限，见 [Linux 硬资源限制](#linux-硬资源限制)。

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

rift solve first.mps --backend highs --time-limit 60 --threads 2 \
  --resource-mode best-effort --no-trust-agent --no-tui \
  --format json --output first-result.json
```

输出和 `first-result.json` 中应有 `status: "optimal"`、`primal_bound: 4.0`、`dual_bound: 4.0` 和 `relative_gap: 0.0`。这个小模型通常很快解完。Observer 默认在任务持续到第 7 秒时启动。

### 使用自己的模型

将 `problem.mps` 换成你从建模工具导出的文本 MPS。如果拿到的是 `.mps.gz`，先用 `gzip -dc problem.mps.gz > problem.mps` 解压。

```sh
rift solve problem.mps --time-limit 600 --threads 4 --memory-mib 4096 \
  --resource-mode best-effort --theme dark --language zh
```

终端界面会显示两条路线的上下界、相对 gap 和进展曲线。`--theme` 支持 `auto`、`dark`、`light`，`--language` 设置 Observer 汇报语言。

| 按键 | 作用 |
| --- | --- |
| `Tab` | 切换 Observer、Adaptive、Baseline 和 Events 面板 |
| `↑` / `↓`、`f` | 滚动日志、切换跟随最新日志 |
| `t`、`?` | 切换主题、显示帮助 |
| `q` 或 `Ctrl+C` | 取消求解，保留已记录结果 |

`rift problem.mps` 是 `rift solve problem.mps` 的简写。用 `rift solve --help` 查看全部参数。

## 批处理与结果

### 无界面运行

```sh
mkdir -p results

rift solve problem.mps --profile research --no-trust-agent --no-observer \
  --time-limit 600 --relative-gap 0.001 --threads 4 --memory-mib 4096 \
  --resource-mode best-effort --no-tui --format json --output results/run.json

rift solve problem.mps --resource-mode best-effort --no-tui --format jsonl \
  > results/progress.jsonl
```

`--format json` 在标准输出打印最终结果，`--output` 额外保存一份 JSON。`--format jsonl` 实时输出单行 JSON 事件，正常结束时最后一条的 `type` 为 `session_finished`，其中 `result` 是最终结果。慢速或中断的读者可能收到截断的实时流，会话目录中仍会写入完整日志和结果。自动化脚本应读取 `status` 判断结论，退出码 `0` 也涵盖 `gap_limit`、`time_limit` 等退出状态。

| 结果字段 | 含义 |
| --- | --- |
| `status` | 整个会话的终止状态，例如 `optimal`、`infeasible`、`gap_limit`、`time_limit`、`resource_limit` |
| `primal_bound` | 已核验的最佳可行解目标值 |
| `dual_bound`、`relative_gap` | 当前全局界和相对差距，未知或不可用的值用 `null` 表示，可查看 `gap.kind` |
| `primal_source`、`dual_source`、`termination.trust` | 解、界和终止结论的来源及信任等级 |
| `solution_artifact` | 最佳可行解相对于会话目录的路径，找到可行解时为 `artifacts/solutions/best.json` |

控制器会检查所有候选解是否满足原 MPS 的变量界、整数条件和约束。默认采信 Agent 报告的对偶界和终止声明。设置 `--no-trust-agent` 会要求对偶界和数学终止结论得到 Baseline 支持，同时仍可采用独立核验通过的 Agent 可行解。v0.1 的独立核验覆盖可行性，结果中的 `optimality_independently_verified` 为 `false`。

### 找到会话、核验解、重放

每次运行写入 `<数据目录>/runs/<session_id>/`。文本模式结尾会打印 `result.json` 的完整路径，JSON 结果里有 `session_id`。默认目录如下。

| 平台 | 数据目录 | 配置文件 |
| --- | --- | --- |
| macOS | `~/Library/Application Support/rift` | `~/Library/Application Support/rift/config.toml` |
| Linux | `~/.local/share/rift` | `~/.config/rift/config.toml` |

Linux 设置了 `XDG_DATA_HOME` 或 `XDG_CONFIG_HOME` 时会使用对应目录。需要自定义时，设置 `RIFT_DATA_DIR`（含登录信息和会话）或者 `RIFT_CONFIG_FILE`（TOML 文件）。使用新的数据目录时，请用同一个 `RIFT_DATA_DIR` 设置执行登录和求解。

接着上面的 `first.mps` 示例，可以直接核验最佳解并重放同一次运行。以下查找命令需要 Python 3。

```sh
rift_run_id=$(python3 -c 'import json; print(json.load(open("first-result.json"))["session_id"])')
case "$(uname -s)" in
  Darwin) rift_default_data="$HOME/Library/Application Support/rift" ;;
  Linux)  rift_default_data="${XDG_DATA_HOME:-$HOME/.local/share}/rift" ;;
esac
rift_session="${RIFT_DATA_DIR:-$rift_default_data}/runs/$rift_run_id"

rift verify "$rift_session/input/model.mps" "$rift_session/artifacts/solutions/best.json"
rift replay "$rift_session" --json > replay-result.json
rift replay "$rift_session" --speed 4
```

`verify` 应返回 `accepted: true` 和 `objective: 4.0`。`replay` 根据日志还原控制器结果。终端回放时按空格暂停，按 `←` / `→` 逐事件查看，按 `+` / `-` 调整速度，按 `q` 退出。

`manifest.json` 记录 Worker 和求解器库的 BLAKE3 哈希，以及已初始化的 Agent 环境。`config.toml` 保存本次生效配置，`events.jsonl` 保存控制器事件，`input/model.mps` 是该次求解的原模型副本。批量评估时，可以将多个会话目录传给 `rift benchmark summarize`。汇总按 Agent 报告、求解器报告、独立核验和无数学结论分别计数。

```sh
rift benchmark summarize "$rift_session"
```

## 配置

### 默认配置

下面是 RIFT 的内置配置。可以将这份 TOML 作为自定义配置的起点。

```toml
[solver]
backend = "highs"
time_limit = 3600.0      # 秒
relative_gap = 0.0001    # 0.01%
trust_agent = true

[adaptive]
effort = "high"
backends = "open"
network = "off"
packages = "offline"

[observer]
enabled = true
effort = "low"
start_delay_seconds = 7
min_interval_seconds = 15
max_interval_seconds = 60

[resources]
disk_limit_mib = 10240    # 10 GiB
enforcement = "auto"

[ui]
theme = "auto"
language = "auto"
refresh_hz = 10
enabled = true
```

运行时默认值还包括以下几项。

| 项目 | 默认行为 |
| --- | --- |
| CPU `threads` | 使用系统报告的可用并行度。两条路线大致平分预算，奇数时 Baseline 多分一条线程，两条路线各至少配置一条。 |
| 内存 `memory_mib` | 使用启动时可用内存的 75%，按 MiB 向下取整，至少为 1 MiB。 |
| Token `token_limit` | 默认无 RIFT 自设的 token 上限。 |
| Codex 模型 | Adaptive 使用 Codex 默认模型。Observer 从可用列表优先选 `nano`，其次 `mini`，再选默认模型或列表中的其他模型。 |
| 资源模式 `auto` | macOS 使用 `best-effort`。Linux 要求 cgroup v2 委派，见 [Linux 硬资源限制](#linux-硬资源限制)。 |
| 输出与语言 | 默认为 `--format text`，交互终端会显示 TUI。Observer 的 `language = "auto"` 随终端区域设置选择中文或英文。 |

`--profile` 需要显式指定。直接运行 `rift solve problem.mps` 时，以上 `[adaptive]` 设置决定工具权限。用下面两条命令可以分别查看内置默认值和当前加载的设置。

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
| `--threads 4` | 两条路线共享的 CPU 预算 |
| `--memory-mib 4096`、`--disk-limit-mib 10240` | 内存和会话磁盘预算，单位为 MiB |
| `--token-limit 30000` | Adaptive 和 Observer 共享的 token 预算 |
| `--no-observer`、`--no-tui` | 关闭进展汇报 Agent、关闭交互界面 |
| `--model`、`--effort` | 选择 Adaptive 使用的 Codex 模型和推理强度，Observer 对应 `--observer-model`、`--observer-effort` |

在新目录中执行 `rift config show > rift.toml` 可以生成一份当前设置，按需编辑后 `export RIFT_CONFIG_FILE="$PWD/rift.toml"`。优先级从低到高为内置默认值、TOML、`--profile`、显式命令行选项。

### Agent 工具与联网

| `--profile` | Agent 可用求解工具 | 联网与包配置 |
| --- | --- | --- |
| `research` | 仅所选 Baseline 后端和通用计算工具 | `off`、`offline` |
| `open` | 已安装、获准的开源后端和库 | `off`、`offline` |
| `performance` | 所有已安装、获授权的后端 | 继承配置，可显式开启联网 |

`--agent-backends` 可接受 `baseline-only`、`open`、`all`，也可传逗号分隔的名单，如 `highs,scip`。`--network off`（默认）关闭 Agent 工具的公网访问和 Web Search，`--network on` 启用两者。Codex 调用模型服务仍需要网络，任务上下文和 Agent 的工具输出可能包含模型数据。

> [!IMPORTANT]
> macOS 上文件、网络和报告套接字受原生沙箱控制。按完整路径启动名单外的独立程序仍可能成功，因此后端名单标记为 `advisory`，无法作为严格对照实验的执行保证。在线会话的后端名单也会标记为 `advisory`。

当本次策略允许 `highs` 后端时（例如默认 `--backend highs`，或在 `--profile open` / `--profile all` 等配置下 `allowed_backends` 包含 `highs`），RIFT 会自动在 Adaptive 工作区内准备一份**天然可写**的 HiGHS 源码副本，可直接原地修改并编译；该次会话的 Baseline 仍继续使用冻结的求解器。需要编译时请安装 C/C++ 工具链和 CMake。可用 `RIFT_HIGHS_SOURCE` 指定另一份本地源码。当策略未启用 `highs` 后端时，不会提供 HiGHS 源码。

RIFT 在 Adaptive 启动前用 uv 创建独立的 `.venv`，并从发行包中预装符合本次策略的 Python 工具。macOS 发行包适配系统 CPython 3.9，Ubuntu 24.04 发行包适配系统 CPython 3.12。Adaptive 收到已安装包及版本的清单，可以直接用 `python` 跑脚本，用 `uv pip list` 查看环境。

`--packages offline`（默认）使用哈希校验过的本地包目录，`rift package install` 可从该目录重装包。`--packages online` 配合 `--network on` 时，Agent 可用 `uv pip install` 在线取包。

若需要自备 wheel，在宿主机的对应 Python 环境中下载并生成索引，再启动求解。

```sh
mkdir -p wheelhouse
python3 -m pip download --only-binary=:all: --dest wheelhouse pip mpmath==1.3.0
rift package index wheelhouse > wheelhouse/packages.lock
export RIFT_WHEELHOUSE="$PWD/wheelhouse"
```

### Linux 硬资源限制

macOS 采用进程树采样和线程配置。Linux 的 `auto` 和 `hard` 模式要求可写的 cgroup v2 子树，并在 `cgroup.subtree_control` 中启用 `cpu`、`memory`、`pids`。如果管理员已经委派了子树，将 `RIFT_CGROUP_ROOT` 指向它并运行 `rift doctor`。

使用 systemd 254 或更新版本、且用户服务可获委派时，可创建一个临时会话。第一段启动一个新 shell，第二段在该 shell 内配置子树并求解。[systemd 资源委派](https://www.freedesktop.org/software/systemd/man/latest/systemd.resource-control.html#Delegate=)

```sh
systemd-run --user --pty --collect --same-dir --setenv="PATH=$PATH" \
  --property=Delegate=yes --property=DelegateSubgroup=launcher bash
```

```sh
rift_leaf=$(awk -F: '$1 == 0 {print $3}' /proc/self/cgroup)
export RIFT_CGROUP_ROOT="/sys/fs/cgroup${rift_leaf%/launcher}"
printf '+cpu +memory +pids\n' > "$RIFT_CGROUP_ROOT/cgroup.subtree_control"
rift doctor
rift solve problem.mps --resource-mode hard --threads 4 --memory-mib 4096
```

如果使用了自定义数据路径或 SDK 环境变量，也在这个 shell 里设置它们。确认诊断显示 `hard cgroup v2 available` 再开始任务。退出 shell 即结束该临时会话。

## 安装其他求解器

发行包自带 HiGHS。选择其他 Baseline 后端时，先安装与系统架构匹配的厂商 SDK，并配置所需许可，再从 RIFT 源码根目录编译对应 Worker。Worker 运行时加载 SDK 共享库。

| `--backend` / Cargo feature | 共享库路径变量 | 厂商文档 |
| --- | --- | --- |
| `highs` | `RIFT_HIGHS_LIBRARY` | [HiGHS](https://github.com/ERGO-Code/HiGHS/releases/tag/v1.15.1) |
| `scip` | `RIFT_SCIP_LIBRARY` | [SCIP 下载](https://www.scipopt.org/index.php#download) |
| `gurobi` | `RIFT_GUROBI_LIBRARY` | [Gurobi C API](https://docs.gurobi.com/projects/optimizer/en/current/reference/c/overview.html) · [许可配置](https://support.gurobi.com/hc/en-us/articles/360013417211-Where-do-I-place-the-Gurobi-license-file-gurobi-lic) |
| `copt` | `RIFT_COPT_LIBRARY` | [COPT 安装与许可配置](https://guide.coap.online/copt/en-doc/install.html) |

以 COPT 为例，把厂商提供的配套 `license.key` 和 `license.dat` 放在 `~/copt/`。下方以 macOS 的 `/Applications/copt80` 为安装目录，请换成实际路径。Linux 设置 `RIFT_COPT_LIBRARY` 时使用安装目录下的 `lib/libcopt.so`。[COPT 设置许可](https://guide.coap.online/copt/en-doc/install.html#setting-up-license)

```sh
cargo build --release --locked -p rift-workers --features copt --bin rift-worker-copt
export RIFT_WORKER_DIR="$PWD/target/release"
export RIFT_COPT_LIBRARY=/Applications/copt80/lib/libcopt.dylib
export COPT_LICENSE_DIR="$HOME/copt"
rift backends

rift solve crates/rift-workers/tests/fixtures/native-shape.mps \
  --backend copt --resource-mode best-effort
```

配置 SCIP 或 Gurobi 时，替换 `--features`、`--bin` 和共享库变量。共享库变量须指向实际库文件的绝对路径，例如 `libscip.so` 或对应版本的 `libgurobi*.dylib` 文件。`rift backends` 显示对应版本后，用小模型做一次求解测试，也可运行[原生 Worker 集成测试](#开发与测试)。

## 从源码构建

需要 Rust 1.96.0、CMake、C/C++ 工具链、Git、Python 3 和前面安装的 Codex CLI 0.172.0。用 Rustup 安装 Rust，仓库的 `rust-toolchain.toml` 会选择固定版本。[Rustup 安装](https://rustup.rs/)

- macOS 安装 Command Line Tools（`xcode-select --install`）和 CMake。已有 Homebrew 时可用 `brew install cmake`。[CMake 下载](https://cmake.org/download/)
- Ubuntu 24.04 执行 `sudo apt update`，再执行 `sudo apt install build-essential cmake git python3 zlib1g-dev`。

在 RIFT 仓库根目录运行下列命令。直接使用 GitHub 的 **Code → Download ZIP** 解压出的源码目录也可以。

```sh
rustup toolchain install 1.96.0 --profile minimal --component rustfmt --component clippy

rift_sources=$(mktemp -d)
git init "$rift_sources/HiGHS"
git -C "$rift_sources/HiGHS" fetch --depth=1 https://github.com/ERGO-Code/HiGHS.git \
  04024d701f79feb8e2f18bc3df0dffc04ef05088
git -C "$rift_sources/HiGHS" checkout --detach FETCH_HEAD

bash scripts/package.sh "$rift_sources/HiGHS"
```

脚本编译 RIFT 和固定版本的 HiGHS，校验离线 wheel，生成协议 Schema，并将压缩包写入 `dist/`。需要重复打包时可以设置 `RIFT_WHEEL_CACHE` 指向已填充的缓存。生成包后按[安装](#安装)解压并设置 `PATH`。[HiGHS 1.15.1](https://github.com/ERGO-Code/HiGHS/releases/tag/v1.15.1)

## 故障排查

| 现象 | 处理 |
| --- | --- |
| `rift: command not found` | 确认解压目录中的 `bin/` 已加入当前 shell 的 `PATH`。 |
| Codex 版本不符或找不到 | 用 `command -v codex` 和 `codex --version` 确认当前命中的是 0.172.0，或设置 `RIFT_CODEX_PATH`。 |
| `AUTH_REQUIRED` | 用求解时相同的 `RIFT_DATA_DIR` 设置执行 `rift login`。SSH 上可用 `rift login --device-auth`。 |
| `rift-worker-… is unavailable` 或加载库失败 | 先运行 `rift backends`。检查 Worker 是否在 `bin/` 或 `RIFT_WORKER_DIR`，再核对 SDK 库的绝对路径和库的架构。COPT 与 Gurobi 也需要对应许可。 |
| Linux `hard cgroup unavailable` | 按上文启用 cgroup 委派，或对该次求解显式加 `--resource-mode best-effort`。 |
| `sandbox probe failed`、`bwrap: loopback: Failed RTM_NEWADDR` | 检查主机是否允许 Codex/Bubblewrap 创建所需的用户和网络命名空间。受限主机可使用符合要求的 Linux 虚拟机。`best-effort` 只切换 CPU、内存限制，Agent 沙箱检查仍会执行。 |
| `.mps.gz` 报 `stream did not contain valid UTF-8` | 先解压成文本 `.mps`，再用 `rift solve` 打开。 |

报告问题时，可附 `rift --version`、`rift doctor` 的相关行、系统架构、实际命令和一份可公开的最小 MPS。分享日志前请检查模型内容及凭据。

## 开发与测试

从源码运行 Adaptive 或执行运行时集成测试时，PATH 中需要有 uv。发行包内置 uv 0.11.23。[uv 安装说明](https://docs.astral.sh/uv/getting-started/installation/)

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features
```

用安装好的包检查原生 HiGHS Worker，将目录变量改成实际解压后的 `bin/` 绝对路径。要测试其他已安装后端，可以修改 `RIFT_TEST_BACKENDS` 并设置相应的共享库和许可环境变量。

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

`rift-core` 包含解析器、核验器和控制器，`rift-workers` 是各求解器的原生适配层，`rift` 包含命令行、Codex 会话和终端界面。[v0.1 设计文档](https://chatgpt.com/s/t_6b0d6d7c89ec8191873505749c57e566)

## 许可

RIFT 当前保留所有权利。第三方组件各自适用其许可证，详情见随发行包提供的 `THIRD_PARTY_NOTICES`。[RIFT 许可证](LICENSE)
