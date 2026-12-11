#!/bin/sh
# Regression cases for HistoryPage.qml, run under quickshell.
#
# The cases load the real Panel.qml. qs.Commons and qs.Ui come from ./stubs
# because the Omarchy shell is not loaded here. Needs a Wayland session.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT INT TERM

mkdir -p "$work/nobin" "$work/data" "$work/logs"
# Same QML without bin/perfo: proves the guard survives a helper that never starts.
cp "$root"/*.qml "$work/nobin/"

export QML_IMPORT_PATH="$here/stubs"
# Recordings written while testing stay out of ~/.local/share.
export XDG_DATA_HOME="$work/data"

failures=0

run_case() {
    case_file=$1
    plugin_root=$2
    name=$(basename "$case_file" .qml)
    log="$work/logs/$name.log"

    PERFO_ROOT="$plugin_root" timeout 60 quickshell -p "$here/$case_file" >"$log" 2>&1 &
    runner=$!
    for _ in $(seq 1 600); do
        grep -q "RESULT " "$log" 2>/dev/null && break
        sleep 0.1
    done
    kill "$runner" 2>/dev/null || true
    wait "$runner" 2>/dev/null || true

    line=$(grep -o "RESULT .*" "$log" | head -1)
    if [ -z "$line" ]; then
        printf '%s\n' "FAIL $name :: sem RESULT (timeout)"
        printf '%s\n' "--- ultimas linhas:" >&2
        tail -5 "$log" >&2
        return 1
    fi

    printf '%s\n' "$line"
    case "$line" in
        "RESULT PASS"*) return 0 ;;
        *)
            printf '%s\n' "--- ultimas linhas:" >&2
            tail -5 "$log" >&2
            return 1
            ;;
    esac
}

run_case tst_record_mask.qml "$root" || failures=$((failures + 1))
run_case tst_save_current.qml "$root" || failures=$((failures + 1))
run_case tst_fetch_guard.qml "$work/nobin" || failures=$((failures + 1))
run_case tst_export_settles.qml "$work/nobin" || failures=$((failures + 1))
run_case tst_process_deadline.qml "$root" || failures=$((failures + 1))
run_case tst_process_deadline_failed_start.qml "$root" || failures=$((failures + 1))
run_case tst_helper_answer.qml "$root" || failures=$((failures + 1))
run_case tst_helper_answer_reset.qml "$root" || failures=$((failures + 1))
run_case tst_dash_temperatures.qml "$root" || failures=$((failures + 1))
run_case tst_save_result_not_stale.qml "$root" || failures=$((failures + 1))

if [ "$failures" -ne 0 ]; then
    printf '\n%s caso(s) falharam\n' "$failures" >&2
    exit 1
fi
printf '\nok\n'
