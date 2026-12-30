# RIFT on Windows with WSL 2

[简体中文](windows.zh-CN.md) · [Installation](installation.md) · [Dashboard controls](configuration.md#terminal-display)

Use Ubuntu 24.04 inside WSL 2 on an **x64** PC. RIFT runs as a Linux program there. The Linux package targets `x86_64`. This walkthrough assumes Windows 11 or Windows 10 version 2004 (build 19041) or later. The package is tested on Ubuntu 24.04 x86-64. WSL host policies may affect live runs.

## 1. Install Ubuntu in PowerShell

Open **PowerShell as Administrator**. Skip installation if Ubuntu 24.04 already appears in `wsl --list --verbose`.

```powershell
wsl --install -d Ubuntu-24.04
```

Restart Windows if prompted. Open Ubuntu from the Start menu and choose a Linux username and password. Back in PowerShell, check that the Ubuntu row has **VERSION 2**.

```powershell
wsl --list --verbose
wsl -d Ubuntu-24.04
```

If your installation shows version 1, back up important files before running `wsl --set-version Ubuntu-24.04 2` in PowerShell. Use the distribution name printed by `wsl --list --verbose`. See [Microsoft's installation guide](https://learn.microsoft.com/en-us/windows/wsl/install) and [WSL commands](https://learn.microsoft.com/en-us/windows/wsl/basic-commands).

## 2. Open RIFT in Ubuntu

**Run the rest of the commands in Ubuntu.** Check for `x86_64` and keep the program in the Linux home directory. This also keeps the Python and Lean caches on the [Linux filesystem](https://learn.microsoft.com/en-us/windows/wsl/filesystems).

```bash
uname -m
cd ~
```

Choose one route. Both end in a directory containing `install.sh`.

**From source**, install the build prerequisites. If Rustup is missing, follow the [Rust installation instructions](https://rust-lang.org/tools/install/) inside Ubuntu and reopen Ubuntu. The repository selects the required compiler.

```bash
sudo apt update
sudo apt install -y git curl ca-certificates build-essential python3 libgmp-dev zlib1g-dev bubblewrap
git clone https://github.com/NJUWallSpider/RIFT.git
cd RIFT
```

**From a Linux archive**, download the [x86-64 package](https://github.com/NJUWallSpider/RIFT/releases/download/v0.7.0/rift-v0.7.0-x86_64-unknown-linux-gnu.tar.gz) and [SHA256SUMS](https://github.com/NJUWallSpider/RIFT/releases/download/v0.7.0/SHA256SUMS). Replace `Alice` with your Windows profile folder. Copy the archive and its checksums to Ubuntu, then extract it there. Skip the build tools.

```bash
downloads="/mnt/c/Users/Alice/Downloads"
pkg=rift-v0.7.0-x86_64-unknown-linux-gnu
mkdir -p ~/rift-install
cd ~/rift-install
cp "$downloads/$pkg.tar.gz" "$downloads/SHA256SUMS" .
grep -F "  $pkg.tar.gz" SHA256SUMS | sha256sum -c - &&
  tar -xzf "$pkg.tar.gz" && cd "$pkg"
```

## 3. Install once and watch the recorded solve

Run this in Ubuntu. The installer adds `rift` to the current shell and future terminals in this WSL distribution.

```bash
source ./install.sh
cd ~
rift demo
```

The archive plays the case offline. The first source build downloads Rust dependencies. Press **Space** to pause, **← / →** to step, **5** for the proof and **Q** to exit. No account or inference is needed for the replay.

## 4. Solve the example and your own model

From an archive, first install the Linux system utilities for live runs. The source route already installed them.

```bash
sudo apt update
sudo apt install -y git curl ca-certificates bubblewrap
```

Live solving uses remote Codex inference and may consume account quota. The model and tool output may enter the remote context. Use a model you are permitted to share. Allow several GB for the one-time Lean and Python setup.

```bash
rift start --device-auth
```

Review the proposed downloads. Follow any sign-in prompt in your Windows browser. Device login must be enabled on the account. If unavailable, run `rift login` in Ubuntu for the regular browser flow. The bundled example should finish with objective **4**. Press **Q** on the finished dashboard to see the result file path.

For `C:\Users\Alice\Downloads\My model.mps.gz`, use the mounted path below. Quotes preserve the space.

```bash
rift solve "/mnt/c/Users/Alice/Downloads/My model.mps.gz"
```

## 5. Upgrade or uninstall

From the new version's directory inside Ubuntu, run `source ./install.sh` again. To remove the CLI, run `rift uninstall` from any Ubuntu directory. Open a new terminal to refresh PATH. Sign-in, settings, cached tools and runs stay in Ubuntu. [What the installer changes](installation.md#uninstall)

## If something stops

- If Ubuntu is missing, check `wsl --list --online` and `wsl --update` in PowerShell. See the [Ubuntu WSL guide](https://documentation.ubuntu.com/wsl/latest/howto/install-ubuntu-wsl2/).
- Run `rift doctor` in Ubuntu. For a first solve, leave CPU allocation at the default. Unequal lane budgets and explicit memory caps require [cgroup delegation](configuration.md#cpu-and-memory-limits).
- If Bubblewrap reports namespace or permission errors, check the WSL configuration and host policy. A Linux host that allows unprivileged namespaces can run the same package. The offline replay works without Bubblewrap.
- If input is redirected or the terminal is very small, try `rift demo --no-tui`.
