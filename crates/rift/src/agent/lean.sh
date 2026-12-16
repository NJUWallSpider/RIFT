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
            set -- "--setup=$RIFT_LEAN_SETUP" "$1"
            if [ -s "$RIFT_LEAN_HEADER" ] && [ -s "$RIFT_LEAN_HEADER.deps" ]; then
                set -- "--incr-load=$RIFT_LEAN_HEADER" "$@"
            fi
        fi ;;
esac
exec "$lean" "$@"
