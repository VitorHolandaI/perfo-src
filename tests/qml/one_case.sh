#!/bin/sh
# Roda UM caso e imprime so a linha RESULT. Usado pelo mutations.py, que
# precisa rodar um caso por vez; o run.sh roda a suite inteira.
# $1 = arquivo do caso, $2 = root (arvore normal) ou nobin (sem bin/perfo).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT INT TERM
mkdir -p "$work/nobin" "$work/data"
cp "$root"/*.qml "$work/nobin/"
export QML_IMPORT_PATH="$here/stubs" XDG_DATA_HOME="$work/data"
if [ "$2" = "nobin" ]; then pr="$work/nobin"; else pr="$root"; fi
log="$work/out.log"
PERFO_ROOT="$pr" timeout 60 quickshell -p "$here/$1" >"$log" 2>&1 &
pid=$!
i=0
while [ $i -lt 600 ]; do grep -q "RESULT " "$log" 2>/dev/null && break; sleep 0.1; i=$((i+1)); done
kill $pid 2>/dev/null || true; wait $pid 2>/dev/null || true
line=$(grep -o "RESULT [A-Z]*" "$log" | head -1)
[ -n "$line" ] && printf '%s\n' "$line" || printf 'RESULT TIMEOUT\n'
