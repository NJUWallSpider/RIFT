# 在 Windows 上用 WSL 2 运行 RIFT

[English](windows.md) · [安装说明](installation.zh-CN.md) · [终端按键](configuration.md#terminal-display)

在 **x64** 电脑上通过 WSL 2 安装 Ubuntu 24.04，之后直接使用 RIFT 的 Linux 版。以下步骤适用于 Windows 11 或 Windows 10 版本 2004（内部版本 19041）及以上。安装包在 Ubuntu 24.04 x86-64 上测试。WSL 主机策略可能影响实际求解。

## 1. 在 PowerShell 中安装 Ubuntu

以管理员身份打开 **PowerShell**。如果 `wsl --list --verbose` 已列出 Ubuntu 24.04，可以跳过安装。

```powershell
wsl --install -d Ubuntu-24.04
```

按提示重启 Windows，从开始菜单打开 Ubuntu，设置 Linux 用户名和密码。回到 PowerShell，检查 Ubuntu 所在行的 **VERSION 为 2**，随后进入 Ubuntu。

```powershell
wsl --list --verbose
wsl -d Ubuntu-24.04
```

如果显示版本 1，请先备份重要文件，再在 PowerShell 运行 `wsl --set-version Ubuntu-24.04 2`。发行版名称以列表为准。参见微软的 [WSL 安装说明](https://learn.microsoft.com/zh-cn/windows/wsl/install)和[常用命令](https://learn.microsoft.com/zh-cn/windows/wsl/basic-commands)。

## 2. 在 Ubuntu 中打开 RIFT

**从这一步起，所有命令都在 Ubuntu 终端中执行。** 确认架构为 `x86_64`。建议把程序和缓存放在 [Linux 文件系统](https://learn.microsoft.com/zh-cn/windows/wsl/filesystems)内。

```bash
uname -m
cd ~
```

下面两种方式任选其一，完成后当前目录都应包含 `install.sh`。

**从源码安装。** 先准备编译工具。如果没有 Rustup，请在 Ubuntu 里按 [Rust 官方说明](https://rust-lang.org/tools/install/)安装并重新打开终端。仓库会选择所需的 Rust 工具链。

```bash
sudo apt update
sudo apt install -y git curl ca-certificates build-essential python3 libgmp-dev zlib1g-dev bubblewrap
git clone https://github.com/NJUWallSpider/RIFT.git
cd RIFT
```

**通过 Linux 安装包运行。** 下载 [x86-64 安装包](https://github.com/NJUWallSpider/RIFT/releases/download/v0.6.1/rift-v0.6.1-x86_64-unknown-linux-gnu.tar.gz) 和 [SHA256SUMS](https://github.com/NJUWallSpider/RIFT/releases/download/v0.6.1/SHA256SUMS)。 把下面的 `Alice` 改成 Windows 用户目录名，将安装包和校验文件一起复制到 Ubuntu。在这里解压即可，使用安装包无需编译。

```bash
downloads="/mnt/c/Users/Alice/Downloads"
pkg=rift-v0.6.1-x86_64-unknown-linux-gnu
mkdir -p ~/rift-install
cd ~/rift-install
cp "$downloads/$pkg.tar.gz" "$downloads/SHA256SUMS" .
grep -F "  $pkg.tar.gz" SHA256SUMS | sha256sum -c - &&
  tar -xzf "$pkg.tar.gz" && cd "$pkg"
```

## 3. 安装一次，回放真实案例

在 Ubuntu 中执行以下命令。在这个 WSL 发行版里，当前终端和新开的终端都能直接用 `rift`。

```bash
source ./install.sh
cd ~
rift demo --language zh
```

安装包可以离线播放。源码首次编译需要下载 Rust 依赖。回放无需登录，不消耗推理额度。按 **空格** 暂停，按 **← / →** 逐步查看，按 **5** 查看证明，按 **Q** 退出。

## 4. 一键配置并求解

使用安装包时，请先安装实际求解所需的系统工具。走源码路线时已经装过，可以跳过。

```bash
sudo apt update
sudo apt install -y git curl ca-certificates bubblewrap
```

实际求解会调用远端 Codex 推理服务，可能消耗账户额度。模型内容和工具输出可能进入远端上下文，请仅使用获准处理的数据。首次安装 Lean 和 Python 环境需要几 GB 空间。

```bash
rift start --device-auth --language zh
```

查看下载清单，按提示确认。若需要登录，在 Windows 浏览器里完成授权。账户需允许设备码登录，如果未启用，可在 Ubuntu 中运行 `rift login` 使用普通浏览器登录。内置示例的目标值应为 **4**。在求解完成的主屏按 **Q**，终端会显示结果文件路径。

例如，Windows 文件 `C:\Users\Alice\Downloads\My model.mps.gz` 在 Ubuntu 下使用以下路径。引号可以保留文件名中的空格。

```bash
rift solve "/mnt/c/Users/Alice/Downloads/My model.mps.gz" --language zh
```

## 5. 升级或卸载

升级时，在 Ubuntu 中进入新版本目录，再次运行 `source ./install.sh`。卸载时，在 Ubuntu 任意目录运行 `rift uninstall`，然后重新打开终端。登录、配置、依赖缓存和求解记录都会保留。[卸载说明](installation.zh-CN.md#卸载)

## 遇到问题时

- 找不到发行版时，在 PowerShell 中运行 `wsl --list --online` 和 `wsl --update`，也可查阅 [Ubuntu 的 WSL 指南](https://documentation.ubuntu.com/wsl/latest/howto/install-ubuntu-wsl2/)。
- 在 Ubuntu 中运行 `rift doctor` 检查环境。第一次实际求解建议保留默认线程设置。两路使用非对称线程数或显式限制内存时，需要 [cgroup 委派](configuration.md#cpu-and-memory-limits)。
- 如果 Bubblewrap 报命名空间或权限错误，请检查 WSL 的配置和主机策略，也可在允许非特权用户命名空间的 Linux 主机上运行同一安装包。离线回放无需 Bubblewrap。
- 终端过小或重定向输入时，可用 `rift demo --language zh --no-tui` 查看文字版。
