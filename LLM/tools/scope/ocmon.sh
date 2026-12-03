#!/usr/bin/env bash
# Lives in portuale/LLM/tools/scope/; see README.md.
# usage: ocmon.sh <slug> <log> [--done RE] [--fail RE] [--stale SECS]
#                           [--empty SECS] [--max SECS] [--poll SECS]
#                           [--grace SECS] [--no-scope]
# Watches one job and returns a verdict instead of sleeping a fixed time:
#   DONE 0, FAILED 1, STALE 2, STOPPED 4, TIMEOUT 5, NO-SCOPE 6.
# Read-only: it never stops the job (use ocstop.sh for that).
set -u

usage() {
    cat <<'EOF'
usage: ocmon.sh <slug> <log> [options]

Returns as soon as the job reaches a verdict, polling every --poll seconds.

  --done RE     last non-empty line means completion
                (default: ^(Status: *)DONE(_WITH_CONCERNS)?$)
  --fail RE     last non-empty line means failure
                (default: ^(Status: *)?BLOCKED)
  --stale SECS  non-empty log with no write for this long -> STALE (60)
  --empty SECS  empty log for this long -> STALE (240)
  --max SECS    overall wait limit -> TIMEOUT (7200)
  --poll SECS   poll interval (3)
  --grace SECS  wait this long for oc-<slug>.scope to appear (10)
  --no-scope    log-only: do not require or watch a systemd scope

Exit: 0 DONE, 1 FAILED, 2 STALE, 4 STOPPED (scope gone, no marker),
      5 TIMEOUT, 6 NO-SCOPE, 64 usage error.
EOF
}

die() { echo "ocmon.sh: $*" >&2; exit 64; }

is_secs() {
    case $1 in ''|*[!0-9.]*) return 1 ;; esac
    case $1 in *.*.*) return 1 ;; esac
    return 0
}

valid_re() {
    printf '' | grep -Eq -- "$1" 2>/dev/null
    [ $? -le 1 ]
}

case ${1:-} in -h|--help) usage; exit 0 ;; esac
[ $# -ge 2 ] || { usage >&2; exit 64; }
slug=$1
log=$2
shift 2

done_re='^(Status:[[:space:]]*)?DONE(_WITH_CONCERNS)?$'
fail_re='^(Status:[[:space:]]*)?BLOCKED([[:space:]]|$)'
stale=60
empty_after=240
max_wait=7200
poll=3
grace=10
no_scope=

while [ $# -gt 0 ]; do
    case $1 in
        --done)
            [ $# -ge 2 ] || die "--done needs a regex"
            done_re=$2; shift 2 ;;
        --fail)
            [ $# -ge 2 ] || die "--fail needs a regex"
            fail_re=$2; shift 2 ;;
        --stale|--empty|--max|--poll|--grace)
            [ $# -ge 2 ] || die "$1 needs a number of seconds"
            is_secs "$2" || die "$1 needs a number of seconds, got '$2'"
            case $1 in
                --stale) stale=$2 ;;
                --empty) empty_after=$2 ;;
                --max) max_wait=$2 ;;
                --poll) poll=$2 ;;
                --grace) grace=$2 ;;
            esac
            shift 2 ;;
        --no-scope) no_scope=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) die "unknown option: $1 (try --help)" ;;
    esac
done

valid_re "$done_re" || die "invalid --done regex: $done_re"
valid_re "$fail_re" || die "invalid --fail regex: $fail_re"
[ "$poll" != 0 ] || die "--poll must be greater than 0"

case $slug in
    oc-*) scope=$slug ;;
    *) scope=oc-$slug ;;
esac
export XDG_RUNTIME_DIR=/run/user/$(id -u)
export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus

fsize() { stat -c %s -- "$log" 2>/dev/null || echo 0; }
fage() {
    m=$(stat -c %Y -- "$log" 2>/dev/null) || { echo -1; return; }
    echo $(( $(date +%s) - m ))
}
active() { systemctl --user is-active --quiet "$scope.scope" 2>/dev/null; }

# Last non-empty line, with CR and ANSI colour removed. The completion marker
# must be the final thing the worker wrote, not text quoted earlier.
last_line() {
    tail -n 200 -- "$log" 2>/dev/null | tr -d '\r' \
        | sed -E 's/\x1b\[[0-9;]*[A-Za-z]//g' \
        | awk 'NF { l=$0 } END {
              sub(/^[[:space:]]+/, "", l); sub(/[[:space:]]+$/, "", l)
              if (l != "") print l }'
}

verdict() { # <code> <name> [detail...]
    code=$1
    name=$2
    shift 2
    printf '%s %s after %ss' "$name" "$slug" "$(( $(date +%s) - start ))"
    [ $# -gt 0 ] && printf ': %s' "$*"
    printf '\n'
    if [ -s "$log" ]; then
        printf -- '--- last 20 lines of %s ---\n' "$log"
        tail -n 20 -- "$log" 2>/dev/null
    fi
    exit "$code"
}

start=$(date +%s)
size0=$(fsize)
seen=

while :; do
    now=$(date +%s)
    [ $(( now - start )) -ge "$max_wait" ] && verdict 5 TIMEOUT "wait limit reached"

    line=$(last_line)
    if [ -n "$line" ]; then
        if printf '%s\n' "$line" | grep -Eq -- "$done_re"; then
            verdict 0 DONE
        fi
        if printf '%s\n' "$line" | grep -Eq -- "$fail_re"; then
            verdict 1 FAILED "$line"
        fi
    fi

    if [ -z "$no_scope" ]; then
        if active; then
            seen=1
        elif [ -n "$seen" ]; then
            verdict 4 STOPPED "scope $scope.scope is gone and the log has no DONE marker"
        elif [ $(( now - start )) -ge "$grace" ]; then
            # The scope can end between two polls, or before the first one.
            # Growth after the monitor started proves the job ran under our
            # watch, so it stopped rather than never existing.
            if [ "$(fsize)" -gt "$size0" ]; then
                verdict 4 STOPPED "scope $scope.scope was gone and the log has no DONE marker"
            fi
            verdict 6 NO-SCOPE "scope $scope.scope never appeared (use --no-scope for a plain log)"
        fi
    fi

    if [ -s "$log" ]; then
        age=$(fage)
        if [ "$age" -ge 0 ] && [ "$age" -ge "$stale" ]; then
            verdict 2 STALE "log unchanged for ${age}s"
        fi
    elif [ $(( now - start )) -ge "$empty_after" ]; then
        verdict 2 STALE "log still empty after $(( now - start ))s"
    fi

    sleep "$poll"
done
