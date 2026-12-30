#!/bin/bash
# Test the delivered CLI without requiring a toolchain, account or network.
set -euo pipefail
release=$(cd "$1" && pwd -P)
previous=
if [[ -n ${3:-} ]]; then previous=$(cd "$3" && pwd -P); fi
mkdir "$2"
work=$(cd "$2" && pwd -P)
cd "$release"
for shell in /bin/bash /bin/zsh; do
    test -x "$shell" || continue
    home="$work/${shell##*/} home"
    mkdir "$home"
    rc=.bashrc
    if [[ $shell == /bin/zsh ]]; then rc=.zshrc; fi
    printf '# original' >"$home/$rc"
    mkdir -p "$home/data/runs" "$home/data/dependencies"
    printf 'existing run' >"$home/data/runs/keep"
    printf 'existing cache' >"$home/data/dependencies/keep"
    if [[ -n $previous ]]; then
        (cd "$previous" && env -i PATH=/usr/bin:/bin SHELL="$shell" HOME="$home" /bin/bash ./install.sh)
        env -i PATH=/usr/bin:/bin HOME="$home" "$home/.local/opt/rift/bin/rift" --version
    fi
    env -i PATH=/usr/bin:/bin SHELL="$shell" HOME="$home" "$shell" -ec '
        source ./install.sh
        first=$PATH
        source ./install.sh
        test "$first" = "$PATH"
        cd "$HOME"
        test "$(command -v rift)" = "$HOME/.local/opt/rift/bin/rift"
        rift demo --language en --no-tui > demo.txt
        grep -F "Dual 0.9999" demo.txt
    '
    test "$(grep -c '^# >>> RIFT CLI >>>' "$home/$rc")" = 1
    grep -Fx '# original' "$home/$rc"
    for binary in bin/*; do cmp "$binary" "$home/.local/opt/rift/$binary"; done
    env -i PATH=/usr/bin:/bin HOME="$home" RC="$rc" "$shell" -ec '
        cd "$HOME"
        source "$HOME/$RC"
        test "$(command -v rift)" = "$HOME/.local/opt/rift/bin/rift"
        rift --version
    '
    bin="$home/.local/opt/rift/bin"
    printf 'user file' >"$bin/keep"
    if [[ -n $previous ]]; then
        # Reinstall the previous CLI, then restore the candidate. No runtime downloads.
        (cd "$previous" && env -i PATH=/usr/bin:/bin SHELL="$shell" HOME="$home" /bin/bash ./install.sh)
        cmp "$previous/bin/rift" "$bin/rift"
        env -i PATH=/usr/bin:/bin HOME="$home" "$bin/rift" demo --no-tui --language zh >"$home/rollback.txt"
        grep -qF '0.9999' "$home/rollback.txt"
        env -i PATH=/usr/bin:/bin SHELL="$shell" HOME="$home" /bin/bash ./install.sh
        cmp bin/rift "$bin/rift"
    fi
    env -i PATH=/usr/bin:/bin SHELL="$shell" HOME="$home" RIFT_DATA_DIR="$home/data" "$bin/rift" uninstall
    for binary in bin/*; do test ! -e "$home/.local/opt/rift/$binary"; done
    test ! -e "$bin/.rift-install"
    test "$(cat "$bin/keep")" = 'user file'
    test "$(cat "$home/$rc")" = '# original'
    test "$(cat "$home/data/runs/keep")" = 'existing run'
    test "$(cat "$home/data/dependencies/keep")" = 'existing cache'
done

mkdir "$work/manual"
env -i PATH=/usr/bin:/bin HOME="$work/manual" SHELL=/bin/bash /bin/bash ./install.sh --no-modify-path
test -x "$work/manual/.local/opt/rift/bin/rift"
test ! -e "$work/manual/.bashrc"
test ! -e "$work/manual/.profile"
