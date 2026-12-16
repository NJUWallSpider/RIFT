#!/bin/sh
# Scratch builds only. The verifier links its own audited sources separately.
leanc="$VERIFT_LEAN_PREFIX/bin/leanc"
for arg do
    case "$arg" in
        -c|-S|-E|-M|-MM|-fsyntax-only|--version|--help|-help|-V|-x)
            exec "$leanc" "$@" ;;
    esac
done
exec "$leanc" "$@" "$RIFT_LEAN_NATIVE"
