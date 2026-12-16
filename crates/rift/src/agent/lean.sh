#!/bin/sh
# Only plain, headerless scratch checks opt into RIFT's default imports.
# Ask the pinned Lean parser, so comments, module and prelude are respected.
lean="$VERIFT_LEAN_PREFIX/bin/lean"
case "$1" in
    -* ) exec "$lean" "$@" ;;
    *.lean)
        if [ "$#" = 1 ] && [ -f "$1" ] &&
           empty=$("$lean" --deps-json /dev/null 2>/dev/null) &&
           header=$("$lean" --deps-json "$1" 2>/dev/null) &&
           [ -n "$empty" ] && [ "$header" = "$empty" ]; then
            profile=base
            if [ -f "$RIFT_LEAN_PROFILE" ] && IFS= read -r selected < "$RIFT_LEAN_PROFILE"; then
                case "$selected" in
                    base|native|cp|cp-native) profile=$selected ;;
                esac
            fi
            setup="$RIFT_LEAN_PROFILES/$profile"
            set -- "--setup=$setup.json" "$1"
            if [ -s "$setup/header" ] && [ -s "$setup/header.deps" ]; then
                set -- "--incr-load=$setup/header" "$@"
            fi
        fi ;;
esac
exec "$lean" "$@"
