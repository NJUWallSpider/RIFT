#!/bin/bash
# Run in a subshell so sourcing the installer changes only PATH.
if (
    if [ -n "${ZSH_VERSION:-}" ]; then
        script=${(%):-%x}
        shell=zsh
    else
        script=${BASH_SOURCE[0]}
        shell=bash
        if [ "$script" = "$0" ]; then
            shell=${SHELL:-bash}
        fi
    fi
    case "$script" in
        */*) cd -P -- "${script%/*}" || exit 1 ;;
    esac
    SHELL="$shell" /bin/bash ./rift install "$@"
); then
    if [ -n "${ZSH_VERSION:-}" ] || [ "${BASH_SOURCE[0]}" != "$0" ]; then
        case " $* " in
            *" --help "*|*" -h "*|*" --no-modify-path "*) ;;
            *)
                case "$PATH:" in
                    "$HOME/.local/opt/rift/bin:"*) ;;
                    *) export PATH="$HOME/.local/opt/rift/bin:$PATH" ;;
                esac
                echo "Ready in this terminal. Try: rift demo"
                ;;
        esac
    fi
else
    return 1 2>/dev/null || exit 1
fi
