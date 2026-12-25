#!/bin/bash
# Test the delivered CLI without requiring a toolchain, account or network.
set -euo pipefail
release=$(cd "$1" && pwd -P)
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
done

mkdir "$work/manual"
env -i PATH=/usr/bin:/bin HOME="$work/manual" SHELL=/bin/bash /bin/bash ./install.sh --no-modify-path
test -x "$work/manual/.local/opt/rift/bin/rift"
test ! -e "$work/manual/.bashrc"
test ! -e "$work/manual/.profile"
