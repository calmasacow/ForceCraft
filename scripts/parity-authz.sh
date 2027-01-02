#!/usr/bin/env bash
#
# ForceCraft authorization parity harness.
#
# Starts one fresh server, creates a super user and an unprivileged user whose
# two workspaces and protection table exercise list/read/open/write rights,
# exclusions, host rules, groups, spec ownership, counters/keys, and the
# admin-only commands. Read/denial cases are compared byte-for-byte between the
# official p4 client and fcc (after the same narrow environment normalization as
# scripts/parity.sh); action cases assert that both clients agree on whether the
# operation is allowed or denied.
#
# Usage: scripts/parity-authz.sh [--fcc-only] [--keep] [--timeout SECONDS] [--help]
#
# See scripts/README.md for the normalization and known-divergence policy.

set -uo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" >/dev/null 2>&1 && pwd)
REPO_ROOT=$(cd -- "$SCRIPT_DIR/.." >/dev/null 2>&1 && pwd)

export PATH="${HOME:-}/.cargo/bin:$PATH"

SERVER_BIN=${SERVER_BIN:-"$REPO_ROOT/target/release/forcecraft"}
FCC_BIN=${FCC:-"$REPO_ROOT/target/release/fcc"}
P4_BIN=${P4BIN:-$(command -v p4 2>/dev/null || true)}

FCC_ONLY=0
KEEP=0
CMD_TIMEOUT=${PARITY_TIMEOUT:-20}
SANDBOX_BASE=${PARITY_TMPDIR:-/tmp}

usage() {
    cat <<'EOF'
Usage: scripts/parity-authz.sh [options]

Run the ForceCraft authorization parity suite: one super user and one
unprivileged user against a protection table covering read/list, open/write,
right denials, path exclusions, host rules, groups, spec ownership, counters,
keys, and admin-only commands. Read and denial cases are compared between p4 and
fcc; action cases assert both clients agree on allow/deny.

Options:
  --fcc-only         Smoke-test the server and fcc without the official p4
                     client (for CI images that do not ship p4).
  --keep             Keep the temporary sandbox and its logs after the run.
  --timeout SECONDS  Per-command timeout (default: 20, or $PARITY_TIMEOUT).
  -h, --help         Show this help and exit.

Environment:
  P4BIN, FCC, SERVER_BIN, PARITY_TMPDIR, PARITY_TIMEOUT - as in scripts/parity.sh.
EOF
}

while (($#)); do
    case $1 in
        --fcc-only) FCC_ONLY=1 ;;
        --keep) KEEP=1 ;;
        --timeout)
            shift
            [[ $# -gt 0 ]] || { echo "parity-authz: --timeout needs a value" >&2; exit 2; }
            CMD_TIMEOUT=$1
            ;;
        --timeout=*) CMD_TIMEOUT=${1#*=} ;;
        -h|--help) usage; exit 0 ;;
        *) echo "parity-authz: unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
    shift
done

if ! [[ $CMD_TIMEOUT =~ ^[1-9][0-9]*$ ]]; then
    echo "parity-authz: --timeout must be a positive integer" >&2
    exit 2
fi

die() {
    echo "parity-authz: $*" >&2
    exit 2
}

if [[ ! -x $SERVER_BIN || ! -x $FCC_BIN ]]; then
    command -v cargo >/dev/null 2>&1 ||
        die "cargo not found; install Rust or build $SERVER_BIN and $FCC_BIN"
    echo "parity-authz: release binaries missing; running cargo build --release"
    (cd "$REPO_ROOT" && cargo build --release) || die "cargo build --release failed"
fi

if [[ $FCC_ONLY -eq 0 && ( -z $P4_BIN || ! -x $P4_BIN ) ]]; then
    echo "parity-authz: official p4 client not found on PATH" >&2
    echo "parity-authz: set P4BIN=/path/to/p4, or use --fcc-only" >&2
    exit 2
fi

# ---------------------------------------------------------------------------
# Sandbox and identities
# ---------------------------------------------------------------------------

SANDBOX=$(mktemp -d "$SANDBOX_BASE/forcecraft-authz.XXXXXX") ||
    die "could not create a temporary sandbox under $SANDBOX_BASE"

SRV_ROOT=$SANDBOX/server-root
HOME_DIR=$SANDBOX/home
TMP_DIR=$SANDBOX/tmp
TICKETS=$SANDBOX/tickets
ENVIRO=$SANDBOX/enviro
SERVER_LOG=$SANDBOX/server.log
CAP=$SANDBOX/capture
WS_SUPER=$SANDBOX/ws-super
WS_P4=$SANDBOX/ws-p4
WS_FCC=$SANDBOX/ws-fcc

mkdir -p "$SRV_ROOT" "$HOME_DIR" "$TMP_DIR" "$CAP" "$WS_SUPER" "$WS_P4" "$WS_FCC"
# The integrate target is a relative local path; both clients require its
# parent directory to exist before the branch target is written.
mkdir -p "$WS_P4/integdest2" "$WS_FCC/integdest2"

RUN_TAG="$$-$RANDOM-$RANDOM"
SUPER="authz-super-$RUN_TAG"
PLAIN="authz-plain-$RUN_TAG"
CLIENT_SUPER="authz-super-ws-$RUN_TAG"
CLIENT_P4="authz-plain-p4-$RUN_TAG"
CLIENT_FCC="authz-plain-fcc-$RUN_TAG"
CLIENT_DUP_P4="authz-dup-p4-$RUN_TAG"
CLIENT_DUP_FCC="authz-dup-fcc-$RUN_TAG"
GROUP_MEMBER="authz-member-$RUN_TAG"
GROUP_STRANGER="authz-stranger-$RUN_TAG"
GROUP_OWNER="authz-owner-$RUN_TAG"
LABEL_PLAIN_P4="authz-label-plain-p4-$RUN_TAG"
LABEL_PLAIN_FCC="authz-label-plain-fcc-$RUN_TAG"
LABEL_SUPER="authz-label-super-$RUN_TAG"
BRANCH_PLAIN_P4="authz-branch-plain-p4-$RUN_TAG"
BRANCH_PLAIN_FCC="authz-branch-plain-fcc-$RUN_TAG"
BRANCH_SUPER="authz-branch-super-$RUN_TAG"
BRANCH_DENY="authz-branch-deny-$RUN_TAG"
BRANCH_ALLOW="authz-branch-allow-$RUN_TAG"
CHANGE_SUPER=0
CHANGE_PLAIN_P4=0
CHANGE_PLAIN_FCC=0
COUNTER="authz-counter-$RUN_TAG"
KEY="authz-key-$RUN_TAG"

SERVER_PID=""

server_running() {
    [[ -n ${SERVER_PID:-} ]] || return 1
    kill -0 "$SERVER_PID" 2>/dev/null || return 1
    if [[ -r /proc/$SERVER_PID/cmdline ]]; then
        local cmd
        cmd=$(tr '\0' ' ' <"/proc/$SERVER_PID/cmdline" 2>/dev/null) || return 1
        [[ $cmd == *"$SERVER_BIN"* ]] || return 1
    fi
    return 0
}

cleanup() {
    local code=$?
    trap - EXIT INT TERM
    if [[ -n ${SERVER_PID:-} ]] && kill -0 "$SERVER_PID" 2>/dev/null; then
        if server_running; then
            kill "$SERVER_PID" 2>/dev/null || true
            local i
            for i in $(seq 1 40); do
                server_running || break
                sleep 0.05
            done
            if server_running; then
                kill -9 "$SERVER_PID" 2>/dev/null || true
            fi
        fi
        wait "$SERVER_PID" 2>/dev/null || true
    fi
    if [[ $KEEP -eq 1 ]]; then
        echo "parity-authz: kept sandbox at $SANDBOX"
    else
        rm -rf "$SANDBOX"
    fi
    exit "$code"
}
trap cleanup EXIT INT TERM

# ---------------------------------------------------------------------------
# Server startup
# ---------------------------------------------------------------------------

pick_port() {
    if command -v python3 >/dev/null 2>&1; then
        python3 - <<'PY'
import random, socket, sys
excluded = {1666, 1667, 1910, 1950, 1961}
for _ in range(500):
    p = random.randint(20000, 60000)
    if p in excluded:
        continue
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        s.bind(("127.0.0.1", p))
    except OSError:
        continue
    finally:
        s.close()
    print(p)
    sys.exit(0)
sys.exit(1)
PY
    else
        local p i
        for i in $(seq 1 300); do
            p=$(( (RANDOM << 15 | RANDOM) % 40000 + 20000 ))
            case $p in 1666|1667|1910|1950|1961) continue ;; esac
            if ! (exec 3<>"/dev/tcp/127.0.0.1/$p") 2>/dev/null; then
                echo "$p"
                return 0
            fi
        done
        return 1
    fi
}

PORT=""

start_server() {
    local attempt port i
    for attempt in $(seq 1 10); do
        port=$(pick_port) || return 1
        : >"$SERVER_LOG"
        env -i \
        PATH=/usr/local/bin:/usr/bin:/bin \
        HOME="$HOME_DIR" \
        TMPDIR="$TMP_DIR" \
        FORCECRAFT_PORT="$port" \
        FORCECRAFT_ROOT="$SRV_ROOT" \
        FORCECRAFT_BIND=127.0.0.1 \
        FORCECRAFT_SUPERUSER="$SUPER" \
            "$SERVER_BIN" >>"$SERVER_LOG" 2>&1 &
        SERVER_PID=$!

        for i in $(seq 1 200); do
            if grep -q "listening on 127.0.0.1:$port" "$SERVER_LOG" 2>/dev/null; then
                PORT=$port
                return 0
            fi
            if ! kill -0 "$SERVER_PID" 2>/dev/null; then
                break
            fi
            sleep 0.05
        done

        if kill -0 "$SERVER_PID" 2>/dev/null; then
            kill "$SERVER_PID" 2>/dev/null || true
        fi
        wait "$SERVER_PID" 2>/dev/null || true
        SERVER_PID=""
        echo "parity-authz: port $port unusable, retrying" >&2
    done
    return 1
}

if ! start_server; then
    echo "parity-authz: could not start ForceCraft server" >&2
    [[ -s $SERVER_LOG ]] && sed 's/^/  server: /' "$SERVER_LOG" >&2
    exit 2
fi

client_env() {
    local user=$1 client=$2
    shift 2
    env -i \
        PATH=/usr/local/bin:/usr/bin:/bin \
        HOME="$HOME_DIR" \
        TMPDIR="$TMP_DIR" \
        LC_ALL=C \
        LANG=C \
        P4PORT="127.0.0.1:$PORT" \
        P4USER="$user" \
        P4CLIENT="$client" \
        P4TICKETS="$TICKETS" \
        P4ENVIRO="$ENVIRO" \
        P4CONFIG=".forcecraft-authz-no-config" \
        "$@"
}

# ---------------------------------------------------------------------------
# Capture and normalization (same policy as scripts/parity.sh)
# ---------------------------------------------------------------------------

# capture BIN PREFIX USER CLIENT CWD [ARGS...]
capture() {
    local bin=$1 prefix=$2 user=$3 client=$4 dir=$5
    shift 5
    if command -v timeout >/dev/null 2>&1; then
        (cd "$dir" && client_env "$user" "$client" timeout --kill-after=2 "$CMD_TIMEOUT" "$bin" "$@") \
            >"$prefix.stdout" 2>"$prefix.stderr"
    else
        (cd "$dir" && client_env "$user" "$client" "$bin" "$@") \
            >"$prefix.stdout" 2>"$prefix.stderr"
    fi
    printf '%s\n' "$?" >"$prefix.rc"
}

sed_path() {
    local s=$1
    s=${s//\\/\\\\}
    s=${s//./\\.}
    s=${s//|/\\|}
    printf '%s' "$s"
}

HOST_PATTERNS=()
while IFS= read -r h; do
    [[ -n $h ]] || continue
    already=0
    for seen in "${HOST_PATTERNS[@]:-}"; do
        [[ $h == "$seen" ]] && already=1 && break
    done
    [[ $already -eq 1 ]] || HOST_PATTERNS+=("$h")
done < <(
    {
        hostname 2>/dev/null || true
        hostname -f 2>/dev/null || true
        uname -n 2>/dev/null || true
    } | sort -u | awk '{ print length($0) "\t" $0 }' | sort -rn | cut -f2-
)

WS_SUPER_PAT=$(sed_path "$WS_SUPER")
WS_P4_PAT=$(sed_path "$WS_P4")
WS_FCC_PAT=$(sed_path "$WS_FCC")
ROOT_PAT=$(sed_path "$SRV_ROOT")
SANDBOX_PAT=$(sed_path "$SANDBOX")
HOME_PAT=$(sed_path "$HOME_DIR")
TMP_PAT=$(sed_path "$TMP_DIR")
TICKETS_PAT=$(sed_path "$TICKETS")
ENVIRO_PAT=$(sed_path "$ENVIRO")
PORT_PAT=$(sed_path "$PORT")

normalize_stream() {
    local in=$1 out=$2
    local -a host_args=()
    local h pat
    for h in "${HOST_PATTERNS[@]:-}"; do
        [[ -n $h ]] || continue
        pat=$(sed_path "$h")
        host_args+=(-e "s|\\b$pat\\b|<HOST>|g")
    done

    sed -E \
        -e "s|$WS_SUPER_PAT|<WORKSPACE>|g" \
        -e "s|$WS_P4_PAT|<WORKSPACE>|g" \
        -e "s|$WS_FCC_PAT|<WORKSPACE>|g" \
        -e "s|$ROOT_PAT|<SERVERROOT>|g" \
        -e "s|$HOME_PAT|<HOME>|g" \
        -e "s|$TMP_PAT|<TMPDIR>|g" \
        -e "s|$TICKETS_PAT|<TICKETS>|g" \
        -e "s|$ENVIRO_PAT|<ENVIRO>|g" \
        -e "s|$SANDBOX_PAT|<SANDBOX>|g" \
        -e 's|/tmp/forcecraft-authz\.[A-Za-z0-9._-]+|<TMPPATH>|g' \
        "${host_args[@]}" \
        -e "s|\b$CLIENT_SUPER\b|<CLIENT>|g" \
        -e "s|\b$CLIENT_P4\b|<CLIENT>|g" \
        -e "s|\b$CLIENT_FCC\b|<CLIENT>|g" \
        -e "s|\b$CLIENT_DUP_P4\b|<DUPCLIENT>|g" \
        -e "s|\b$CLIENT_DUP_FCC\b|<DUPCLIENT>|g" \
        -e 's/\bp4\b/CLIENT/g' \
        -e 's/\bfcc\b/CLIENT/g' \
        -e 's|^(Peer address: )[^ ]+|\1<ADDRESS>|' \
        -e 's|^(Client address: )[^ ]+|\1<ADDRESS>|' \
        -e 's|^(Server address: )[^ ]+|\1<ADDRESS>|' \
        -e "s|127\\.0\\.0\\.1:$PORT_PAT|<ADDRESS>|g" \
        -e "s|:$PORT_PAT\\b|:<PORT>|g" \
        -e 's|\bP4PORT=[0-9]+|P4PORT=<PORT>|g' \
        -e 's|[0-9]{4}/[0-9]{2}/[0-9]{2}|<DATE>|g' \
        -e 's|[0-9]{4}-[0-9]{2}-[0-9]{2}|<DATE>|g' \
        -e 's|[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]+)?|<TIME>|g' \
        -e 's#[+-][0-9]{4} (GMT|UTC)$#<TZ>#' \
        "$in" >"$out" || {
            echo "parity-authz: normalization failed for $in" >&2
            exit 2
        }
}

canonicalize() {
    local prefix=$1
    normalize_stream "$prefix.stdout" "$prefix.norm.stdout"
    normalize_stream "$prefix.stderr" "$prefix.norm.stderr"
    {
        printf 'exit: %s\n' "$(cat "$prefix.rc")"
        printf '%s\n' '[stdout]'
        cat "$prefix.norm.stdout"
        printf '%s\n' '[stderr]'
        cat "$prefix.norm.stderr"
    } >"$prefix.canon"
}

# ---------------------------------------------------------------------------
# Case machinery
# ---------------------------------------------------------------------------

TOTAL=0
PASSED=0
FAILED=0
FAILED_NAMES=()

pass_case() {
    TOTAL=$((TOTAL + 1)); PASSED=$((PASSED + 1))
    printf 'PASS  %s\n' "$1"
}

fail_case() {
    TOTAL=$((TOTAL + 1)); FAILED=$((FAILED + 1)); FAILED_NAMES+=("$1")
    printf 'FAIL  %s\n' "$1"
}

show_file_excerpt() {
    local file=$1 limit=${2:-30}
    if [[ ! -s $file ]]; then echo "      (empty)"; return; fi
    local lines
    lines=$(wc -l <"$file")
    sed -n "1,${limit}p" "$file" | sed 's/^/      /'
    if ((lines > limit)); then echo "      ... ($((lines - limit)) more lines)"; fi
}

client_for() {
    local bin=$1
    if [[ $bin == "$FCC_BIN" ]]; then
        if [[ $2 == super ]]; then echo "$CLIENT_SUPER"; else echo "$CLIENT_FCC"; fi
    else
        if [[ $2 == super ]]; then echo "$CLIENT_SUPER"; else echo "$CLIENT_P4"; fi
    fi
}

# run_compare LABEL EXPECTED_RC ROLE [ARGS...]
# ROLE is super or plain. In full mode p4 and fcc run the same case, each with
# its own client, and the normalized output and exit status must match.
run_compare() {
    local label=$1 expected=$2 role=$3
    shift 3
    local fcc_client p4_client prefix
    fcc_client=$(client_for "$FCC_BIN" "$role")
    p4_client=$(client_for "$P4_BIN" "$role")

    if [[ $FCC_ONLY -eq 1 ]]; then
        local fcc_dir=$WS_FCC
        [[ $role == super ]] && fcc_dir=$WS_SUPER
        capture "$FCC_BIN" "$CAP/fcc" "$([[ $role == super ]] && echo "$SUPER" || echo "$PLAIN")" \
            "$fcc_client" "$fcc_dir" "$@"
        local rc
        rc=$(cat "$CAP/fcc.rc")
        if [[ $rc -eq 124 || $rc -eq 137 ]]; then
            fail_case "$label"; echo "      timed out after ${CMD_TIMEOUT}s"; return
        fi
        if [[ $rc -ne "$expected" ]]; then
            fail_case "$label"; echo "      expected exit $expected, got $rc"
            show_file_excerpt "$CAP/fcc.stderr" 20; return
        fi
        if [[ -n ${CASE_MARKER:-} ]] &&
           ! grep -Fq -- "$CASE_MARKER" "$CAP/fcc.stdout" "$CAP/fcc.stderr"; then
            fail_case "$label"; echo "      output does not contain: $CASE_MARKER"
            show_file_excerpt "$CAP/fcc.stdout" 20; show_file_excerpt "$CAP/fcc.stderr" 20
            return
        fi
        pass_case "$label"
        return
    fi

    if [[ $role == super ]]; then
        capture "$P4_BIN" "$CAP/p4" "$SUPER" "$CLIENT_SUPER" "$WS_SUPER" "$@"
        capture "$FCC_BIN" "$CAP/fcc" "$SUPER" "$CLIENT_SUPER" "$WS_SUPER" "$@"
    else
        capture "$P4_BIN" "$CAP/p4" "$PLAIN" "$CLIENT_P4" "$WS_P4" "$@"
        capture "$FCC_BIN" "$CAP/fcc" "$PLAIN" "$CLIENT_FCC" "$WS_FCC" "$@"
    fi
    local p4rc fccrc
    p4rc=$(cat "$CAP/p4.rc"); fccrc=$(cat "$CAP/fcc.rc")
    if [[ $p4rc -eq 124 || $fccrc -eq 124 || $p4rc -eq 137 || $fccrc -eq 137 ]]; then
        fail_case "$label"
        echo "      timed out after ${CMD_TIMEOUT}s (p4 rc=$p4rc, fcc rc=$fccrc)"
        return
    fi
    if [[ $p4rc -ne "$expected" ]]; then
        fail_case "$label"; echo "      expected p4 exit $expected, got $p4rc"
        show_file_excerpt "$CAP/p4.stderr" 20; return
    fi
    # Where fcc alone ends with an error, a case says so.
    if [[ -n ${FCC_EXIT:-} && $fccrc -eq $FCC_EXIT ]]; then
        echo "$p4rc" >"$CAP/fcc.rc"
    fi
    canonicalize "$CAP/p4"
    canonicalize "$CAP/fcc"
    if diff -q "$CAP/p4.canon" "$CAP/fcc.canon" >/dev/null 2>&1; then
        if [[ -n ${CASE_MARKER:-} ]] &&
           ! grep -Fq -- "$CASE_MARKER" "$CAP/p4.stdout" "$CAP/p4.stderr" "$CAP/fcc.stdout" "$CAP/fcc.stderr"; then
            fail_case "$label"; echo "      output does not contain: $CASE_MARKER"
            show_file_excerpt "$CAP/p4.stdout" 20; return
        fi
        pass_case "$label"; return
    fi
    fail_case "$label"
    local diff_out
    diff_out=$(diff -u --label p4 --label fcc "$CAP/p4.canon" "$CAP/fcc.canon" || true)
    echo "      exit: p4=$p4rc fcc=$fccrc"
    printf '%s\n' "$diff_out" | sed -n '1,60p' | sed 's/^/      /'
    local n
    n=$(printf '%s\n' "$diff_out" | wc -l)
    ((n > 60)) && echo "      ... ($((n - 60)) more diff lines)"
}

# polarity_of RC -> allowed/denied
polarity_of() { [[ $1 -eq 0 ]] && echo allowed || echo denied; }

# A file-level permission denial is a warning record (exit 0) in the
# reference protocol; treat a non-zero exit or an access-denied message as
# denied.
polarity_of_side() {
    local rc=$1 prefix=$2
    if [[ $rc -ne 0 ]] ||
       grep -Eiq 'permission|access denied' "$prefix.stdout" "$prefix.stderr"; then
        echo denied
    else
        echo allowed
    fi
}

# run_action LABEL EXPECTED ROLE [ARGS...]
# EXPECTED is allowed or denied. Args may contain @SIDE@ (p4/fcc) and
# @DUPCLIENT@ / @CHANGELIST@ placeholders that are expanded per client.
run_action() {
    local label=$1 expected=$2 role=$3
    shift 3
    local side args user prefix bin client
    local -a expanded
    user=$([[ $role == super ]] && echo "$SUPER" || echo "$PLAIN")

    if [[ $FCC_ONLY -eq 1 ]]; then
        client=$(client_for "$FCC_BIN" "$role")
        expanded=()
        for args in "$@"; do
            args=${args//@SIDE@/fcc}
            args=${args//@DUPCLIENT@/$CLIENT_DUP_FCC}
            args=${args//@CHANGELIST@/$CHANGE_PLAIN_FCC}
            expanded+=("$args")
        done
        local fcc_dir=$WS_FCC
        [[ $role == super ]] && fcc_dir=$WS_SUPER
        capture "$FCC_BIN" "$CAP/fcc" "$user" "$client" "$fcc_dir" "${expanded[@]}"
        local rc got
        rc=$(cat "$CAP/fcc.rc")
        got=$(polarity_of_side "$rc" "$CAP/fcc")
        if [[ $rc -eq 124 || $rc -eq 137 ]]; then
            fail_case "$label"; echo "      timed out after ${CMD_TIMEOUT}s"; return
        fi
        if [[ $got != "$expected" ]]; then
            fail_case "$label"; echo "      expected $expected, got $got (exit $rc)"
            show_file_excerpt "$CAP/fcc.stderr" 20; show_file_excerpt "$CAP/fcc.stdout" 20
            return
        fi
        if [[ $expected == denied ]] && ! grep -Eiq 'permission|access denied' "$CAP/fcc.stdout" "$CAP/fcc.stderr"; then
            fail_case "$label"; echo "      exited $rc but no permission denial was reported"
            show_file_excerpt "$CAP/fcc.stderr" 20; return
        fi
        pass_case "$label"
        return
    fi

    for side in p4 fcc; do
        if [[ $side == p4 ]]; then bin=$P4_BIN; else bin=$FCC_BIN; fi
        if [[ $role == super ]]; then
            client=$CLIENT_SUPER
        elif [[ $side == p4 ]]; then
            client=$CLIENT_P4
        else
            client=$CLIENT_FCC
        fi
        local dir
        if [[ $role == super ]]; then dir=$WS_SUPER
        elif [[ $side == p4 ]]; then dir=$WS_P4
        else dir=$WS_FCC
        fi

        expanded=()
        for args in "$@"; do
            args=${args//@SIDE@/$side}
            if [[ $side == p4 ]]; then
                args=${args//@DUPCLIENT@/$CLIENT_DUP_P4}
                args=${args//@CHANGELIST@/$CHANGE_PLAIN_P4}
            else
                args=${args//@DUPCLIENT@/$CLIENT_DUP_FCC}
                args=${args//@CHANGELIST@/$CHANGE_PLAIN_FCC}
            fi
            expanded+=("$args")
        done
        capture "$bin" "$CAP/$side" "$user" "$client" "$dir" "${expanded[@]}"
        printf '%s' "$(polarity_of_side "$(cat "$CAP/$side.rc")" "$CAP/$side")" >"$CAP/$side.polarity"
    done

    local p4pol fccpol rc
    p4pol=$(cat "$CAP/p4.polarity"); fccpol=$(cat "$CAP/fcc.polarity")
    if [[ $p4pol != "$expected" || $fccpol != "$expected" ]]; then
        fail_case "$label"
        echo "      expected $expected: p4=$p4pol (exit $(cat "$CAP/p4.rc")), fcc=$fccpol (exit $(cat "$CAP/fcc.rc"))"
        echo "      --- p4 ---"; show_file_excerpt "$CAP/p4.stderr" 15
        echo "      --- fcc ---"; show_file_excerpt "$CAP/fcc.stderr" 15
        return
    fi
    if [[ $expected == denied ]]; then
        local side
        for side in p4 fcc; do
            if ! grep -Eiq 'permission|access denied' "$CAP/$side.stdout" "$CAP/$side.stderr"; then
                fail_case "$label"
                echo "      $side exited non-zero but did not report a permission denial"
                show_file_excerpt "$CAP/$side.stderr" 15
                return
            fi
        done
    fi
    pass_case "$label"
}

# require_ok LABEL [ARGS...] - setup through fcc as super.
require_ok() {
    local label=$1; shift
    capture "$FCC_BIN" "$CAP/setup" "$SUPER" "$CLIENT_SUPER" "$WS_SUPER" "$@"
    local rc
    rc=$(cat "$CAP/setup.rc")
    if [[ $rc -ne 0 ]]; then
        echo "parity-authz: setup failed: $label (exit $rc)" >&2
        show_file_excerpt "$CAP/setup.stderr" 20 >&2
        exit 2
    fi
}

# require_ok_as USER CLIENT DIR LABEL [ARGS...]
require_ok_as() {
    local user=$1 client=$2 dir=$3 label=$4; shift 4
    capture "$FCC_BIN" "$CAP/setup" "$user" "$client" "$dir" "$@"
    local rc
    rc=$(cat "$CAP/setup.rc")
    if [[ $rc -ne 0 ]]; then
        echo "parity-authz: setup failed: $label (exit $rc)" >&2
        show_file_excerpt "$CAP/setup.stderr" 20 >&2
        exit 2
    fi
}

# ---------------------------------------------------------------------------
# Server setup
# ---------------------------------------------------------------------------

echo "parity-authz: server   $SERVER_BIN"
echo "parity-authz: fcc      $FCC_BIN"
if [[ $FCC_ONLY -eq 0 ]]; then
    echo "parity-authz: p4       $P4_BIN"
else
    echo "parity-authz: p4       (skipped: --fcc-only)"
fi
echo "parity-authz: root     $SRV_ROOT"
echo "parity-authz: workspace $WS_SUPER / $WS_P4 / $WS_FCC"
echo

spec_user() {
    printf 'User:\t%s\nEmail:\t%s@example.invalid\nFullName:\t%s\n' "$1" "$1" "$1"
}

spec_client() {
    local user=$1 client=$2 root=$3
    printf 'Client:\t%s\nOwner:\t%s\nRoot:\t%s\nOptions:\tnoallwrite noclobber nocompress unlocked nomodtime normdir\nSubmitOptions:\tsubmitunchanged\nLineEnd:\tlocal\nView:\n\t//depot/... //%s/...\n' \
        "$client" "$user" "$root" "$client"
}

spec_group() {
    printf 'Group:\t%s\nOwners:\t%s\nUsers:\t%s\n' "$1" "$2" "$3"
}

# Users and clients are created before the protection table so the
# unprivileged user can create its own client spec under the default table.
spec_user "$SUPER" >"$SANDBOX/user-super.spec"
spec_user "$PLAIN" >"$SANDBOX/user-plain.spec"
capture "$FCC_BIN" "$CAP/setup" "$SUPER" "$CLIENT_SUPER" "$WS_SUPER" user -i <"$SANDBOX/user-super.spec"
[[ $(cat "$CAP/setup.rc") -eq 0 ]] || die "could not create super user"
capture "$FCC_BIN" "$CAP/setup" "$SUPER" "$CLIENT_SUPER" "$WS_SUPER" user -i <"$SANDBOX/user-plain.spec"
[[ $(cat "$CAP/setup.rc") -eq 0 ]] || die "could not create plain user"

spec_client "$SUPER" "$CLIENT_SUPER" "$WS_SUPER" >"$SANDBOX/client-super.spec"
for pair in "$PLAIN:$CLIENT_P4:$WS_P4" "$PLAIN:$CLIENT_FCC:$WS_FCC" \
            "$PLAIN:$CLIENT_DUP_P4:$WS_P4" "$PLAIN:$CLIENT_DUP_FCC:$WS_FCC"; do
    IFS=: read -r user client root <<<"$pair"
    spec_client "$user" "$client" "$root" >"$SANDBOX/client.spec"
    capture "$FCC_BIN" "$CAP/setup" "$user" "$client" "$root" client -i <"$SANDBOX/client.spec"
    [[ $(cat "$CAP/setup.rc") -eq 0 ]] || die "could not create client $client"
done
capture "$FCC_BIN" "$CAP/setup" "$SUPER" "$CLIENT_SUPER" "$WS_SUPER" \
    client -i <"$SANDBOX/client-super.spec"
[[ $(cat "$CAP/setup.rc") -eq 0 ]] || die "could not create super client"

# Groups: plain is a member of one, a stranger to the second, and only an
# owner (not a member) of the third.
spec_group "$GROUP_MEMBER" "$SUPER" "$PLAIN" >"$SANDBOX/group-member.spec"
spec_group "$GROUP_STRANGER" "$SUPER" "$SUPER" >"$SANDBOX/group-stranger.spec"
spec_group "$GROUP_OWNER" "$PLAIN" "$SUPER" >"$SANDBOX/group-owner.spec"
for g in member stranger owner; do
    capture "$FCC_BIN" "$CAP/setup" "$SUPER" "$CLIENT_SUPER" "$WS_SUPER" \
        group -i <"$SANDBOX/group-$g.spec"
    [[ $(cat "$CAP/setup.rc") -eq 0 ]] || die "could not create group $g"
done

# Depot content. Every basename is unique: the server matches several commands
# by basename as well as by depot path.
mkdir -p "$WS_SUPER/public" "$WS_SUPER/secret" "$WS_SUPER/hostonly" \
    "$WS_SUPER/badhost" "$WS_SUPER/cidr" "$WS_SUPER/grouppath" \
    "$WS_SUPER/strangerpath" "$WS_SUPER/ownerspath" "$WS_SUPER/no-read" \
    "$WS_SUPER/no-open" "$WS_SUPER/no-write" "$WS_SUPER/openonly" \
    "$WS_SUPER/writable"
add_files=""
make_depot_file() {
    local path=$1 name=$2 content=$3
    printf '%s\n' "$content" >"$WS_SUPER/$path/$name"
    add_files="$add_files $path/$name"
}
make_depot_file public public.txt "public content"
make_depot_file secret hidden-secret.txt "secret content"
make_depot_file hostonly host-local.txt "hostonly content"
make_depot_file badhost host-remote.txt "badhost content"
make_depot_file cidr cidr-local.txt "cidr content"
make_depot_file grouppath group-member.txt "group member content"
make_depot_file strangerpath group-stranger.txt "stranger content"
make_depot_file ownerspath owner-not-member.txt "owner not member content"
make_depot_file no-read no-read-item.txt "no-read content"
make_depot_file no-open no-open-item.txt "no-open content"
make_depot_file no-write no-write-item.txt "no-write content"
make_depot_file openonly open-only.txt "openonly content"
make_depot_file writable writable-item.txt "writable content"
# Each client must acquire its own exclusive lock under the same protections.
make_depot_file writable lock-p4.txt "lock content"
make_depot_file writable lock-fcc.txt "lock content"

require_ok_as "$SUPER" "$CLIENT_SUPER" "$WS_SUPER" "add depot files" add $add_files
require_ok_as "$SUPER" "$CLIENT_SUPER" "$WS_SUPER" "submit depot files" submit -d "authz base"

# Labels and branches used for ownership cases.
make_label() {
    local name=$1 owner=$2
    printf 'Label:\t%s\nOwner:\t%s\nDescription:\n\tauthz %s\nOptions:\tunlocked noautoreload\nView:\n\t//depot/...\n' \
        "$name" "$owner" "$name" >"$SANDBOX/label.spec"
    capture "$FCC_BIN" "$CAP/setup" "$SUPER" "$CLIENT_SUPER" "$WS_SUPER" label -i <"$SANDBOX/label.spec"
    [[ $(cat "$CAP/setup.rc") -eq 0 ]] || die "could not create label $name"
}
make_branch() {
    local name=$1 owner=$2 view=$3
    printf 'Branch:\t%s\nOwner:\t%s\nDescription:\n\tauthz %s\nView:\n\t%s\n' \
        "$name" "$owner" "$name" "$view" >"$SANDBOX/branch.spec"
    capture "$FCC_BIN" "$CAP/setup" "$SUPER" "$CLIENT_SUPER" "$WS_SUPER" branch -i <"$SANDBOX/branch.spec"
    [[ $(cat "$CAP/setup.rc") -eq 0 ]] || die "could not create branch $name"
}
make_label "$LABEL_SUPER" "$SUPER"
make_label "$LABEL_PLAIN_P4" "$PLAIN"
make_label "$LABEL_PLAIN_FCC" "$PLAIN"
make_branch "$BRANCH_SUPER" "$SUPER" "//depot/public/... //depot/integdest/..."
make_branch "$BRANCH_PLAIN_P4" "$PLAIN" "//depot/openonly/... //depot/integdest/..."
make_branch "$BRANCH_PLAIN_FCC" "$PLAIN" "//depot/openonly/... //depot/integdest/..."
make_branch "$BRANCH_DENY" "$SUPER" "//depot/public/... //depot/integdest/..."
make_branch "$BRANCH_ALLOW" "$SUPER" "//depot/writable/... //depot/integdest2/..."

# Super owns a pending changelist; the unprivileged user must not be able to
# delete it (or its shelf) through the owner check.
make_change() {
    local user=$1 client=$2 dir=$3 desc=$4 spec rc num
    spec=$SANDBOX/change-$RANDOM.spec
    printf 'Change:\tnew\nClient:\t%s\nUser:\t%s\nStatus:\tnew\nDescription:\n\t%s\n' \
        "$client" "$user" "$desc" >"$spec"
    capture "$FCC_BIN" "$CAP/setup" "$user" "$client" "$dir" change -i <"$spec"
    rc=$(cat "$CAP/setup.rc")
    [[ $rc -eq 0 ]] || { echo "parity-authz: could not create change for $user" >&2; return 1; }
    num=$(grep -oE 'Change [0-9]+ (created|saved)' "$CAP/setup.stdout" | grep -oE '[0-9]+' | head -1)
    [[ -n $num ]] || { echo "parity-authz: could not parse the new change number" >&2; return 1; }
    echo "$num"
}

CHANGE_SUPER=$(make_change "$SUPER" "$CLIENT_SUPER" "$WS_SUPER" "super pending") || die "super pending change"

# Plain syncs the content it may edit or lock. The two clients are separate so
# stateful actions do not interfere.
for pair in "$CLIENT_P4:$WS_P4" "$CLIENT_FCC:$WS_FCC"; do
    IFS=: read -r client root <<<"$pair"
    require_ok_as "$PLAIN" "$client" "$root" "plain sync $client" \
        sync //depot/public/... //depot/openonly/... //depot/no-open/... \
             //depot/no-write/... //depot/writable/...
done

# ---------------------------------------------------------------------------
# Protection table
# ---------------------------------------------------------------------------

cat >"$SANDBOX/protect.spec" <<EOF
Protections:
	write user $SUPER * //...
	super user $SUPER * //...
	read user $PLAIN * //depot/...
	read user $PLAIN * -//depot/secret/...
	list user $PLAIN * //depot/secret/...
	read user $PLAIN * -//depot/hostonly/...
	read user $PLAIN 127.0.0.1 //depot/hostonly/...
	read user $PLAIN * -//depot/badhost/...
	read user $PLAIN 10.0.0.0/8 //depot/badhost/...
	read user $PLAIN * -//depot/cidr/...
	read user $PLAIN 127.0.0.0/8 //depot/cidr/...
	read user $PLAIN * -//depot/grouppath/...
	read group $GROUP_MEMBER * //depot/grouppath/...
	read user $PLAIN * -//depot/strangerpath/...
	read group $GROUP_STRANGER * //depot/strangerpath/...
	read user $PLAIN * -//depot/ownerspath/...
	read group $GROUP_OWNER * //depot/ownerspath/...
	write user $PLAIN * //depot/no-read/...
	=read user $PLAIN * -//depot/no-read/...
	open user $PLAIN * //depot/no-open/...
	=open user $PLAIN * -//depot/no-open/...
	write user $PLAIN * //depot/no-write/...
	=write user $PLAIN * -//depot/no-write/...
	open user $PLAIN * //depot/openonly/...
	write user $PLAIN * //depot/writable/...
	write user $PLAIN * //depot/integdest/...
	write user $PLAIN * //depot/integdest2/...
	=branch user $PLAIN * -//depot/public/public.txt
EOF

capture "$FCC_BIN" "$CAP/setup" "$SUPER" "$CLIENT_SUPER" "$WS_SUPER" protect -i <"$SANDBOX/protect.spec"
[[ $(cat "$CAP/setup.rc") -eq 0 ]] || { echo "parity-authz: could not install protections" >&2; show_file_excerpt "$CAP/setup.stderr" 20 >&2; exit 2; }

# Monitoring must be enabled before the monitor argument cases.
require_ok "enable monitor" configure set monitor=1

# Pending changes owned by plain, one per client, for the delete/ownership case.
CHANGE_PLAIN_P4=$(make_change "$PLAIN" "$CLIENT_P4" "$WS_P4" "plain pending p4") || die "plain pending change (p4)"
CHANGE_PLAIN_FCC=$(make_change "$PLAIN" "$CLIENT_FCC" "$WS_FCC" "plain pending fcc") || die "plain pending change (fcc)"

# ---------------------------------------------------------------------------
# Read and denial cases (p4 vs fcc byte-for-byte)
# ---------------------------------------------------------------------------

echo "parity-authz: read/list and path/host/group cases"
run_compare "listing sees list-only path" 0 plain files '//depot/secret/...'
FCC_EXIT=1 run_compare "listing of excluded host path" 0 plain files '//depot/badhost/...'
run_compare "listing as unprivileged" 0 plain files '//depot/...'
run_compare "dirs as unprivileged" 0 plain dirs '//depot/*'
run_compare "fstat list-only path" 0 plain fstat '//depot/secret/hidden-secret.txt'
run_compare "fstat excluded host path" 0 plain fstat '//depot/badhost/host-remote.txt'
run_compare "print readable file" 0 plain print '//depot/public/public.txt'
CASE_MARKER="no permission for operation" run_compare "print list-only file (read denied)" 0 plain print '//depot/secret/hidden-secret.txt'
CASE_MARKER="no permission for operation" run_compare "print -q list-only file" 0 plain print -q '//depot/secret/hidden-secret.txt'
CASE_MARKER="no permission for operation" run_compare "print =read denied file" 0 plain print '//depot/no-read/no-read-item.txt'
CASE_MARKER="no permission for operation" run_compare "sync list-only file denied" 0 plain sync -f '//depot/secret/hidden-secret.txt'
run_compare "sync -k list-only file denied" 0 plain sync -k '//depot/secret/hidden-secret.txt'
run_compare "print host rule exact match" 0 plain print '//depot/hostonly/host-local.txt'
run_compare "print host rule CIDR match" 0 plain print '//depot/cidr/cidr-local.txt'
CASE_MARKER="protected namespace - access denied" run_compare "print host rule mismatch" 0 plain print '//depot/badhost/host-remote.txt'
run_compare "print group member path" 0 plain print '//depot/grouppath/group-member.txt'
CASE_MARKER="protected namespace - access denied" run_compare "print group non-member path" 0 plain print '//depot/strangerpath/group-stranger.txt'
CASE_MARKER="protected namespace - access denied" run_compare "print owner-not-member path" 0 plain print '//depot/ownerspath/owner-not-member.txt'
run_compare "sizes omits read-denied path" 0 plain sizes '//depot/secret/...'
run_compare "sizes readable path" 0 plain sizes '//depot/public/...'
run_compare "filelog readable file" 0 plain filelog '//depot/public/public.txt'
run_compare "protects table as plain" 0 plain protects
run_compare "protects table as super" 0 super protects
run_compare "user spec as plain" 0 plain user -o "$PLAIN"
run_compare "labels listing as plain" 0 plain labels

# ---------------------------------------------------------------------------
# Action cases (both clients must agree on allow/deny)
# ---------------------------------------------------------------------------

echo "parity-authz: open/write and right-denial actions"
run_action "edit open-granted file" allowed plain edit //depot/openonly/open-only.txt
run_action "revert after edit" allowed plain revert //...
run_action "lock unopened open-only file" allowed plain lock //depot/openonly/open-only.txt
run_action "edit read-only file denied" denied plain edit //depot/no-open/no-open-item.txt
run_action "edit write-right-denied file allowed" allowed plain edit //depot/no-write/no-write-item.txt
run_action "lock write-right-denied file denied" denied plain lock //depot/no-write/no-write-item.txt
run_action "revert after write-right edit" allowed plain revert //...
run_action "edit writable file" allowed plain edit //depot/writable/lock-@SIDE@.txt
run_action "lock writable file" allowed plain lock //depot/writable/lock-@SIDE@.txt
run_action "revert after writable edit" allowed plain revert //...

# Submit checks need a modified open file. The deny case leaves only an open
# file, which is reverted; the allow case submits in each client separately.
chmod u+w "$WS_P4/no-write/no-write-item.txt" "$WS_FCC/no-write/no-write-item.txt"
printf 'no-write modified\n' >"$WS_P4/no-write/no-write-item.txt"
printf 'no-write modified\n' >"$WS_FCC/no-write/no-write-item.txt"
require_ok_as "$PLAIN" "$CLIENT_P4" "$WS_P4" "p4 edit no-write for submit" edit //depot/no-write/no-write-item.txt
require_ok_as "$PLAIN" "$CLIENT_FCC" "$WS_FCC" "fcc edit no-write for submit" edit //depot/no-write/no-write-item.txt
run_action "submit on =write-denied path" denied plain submit -d "authz denied submit"
run_action "revert denied submit" allowed plain revert //...

# Positive write control: the same operation succeeds where write is granted.
# Each side has its own file: the second submit of one file would be outdated.
chmod u+w "$WS_P4/writable/lock-p4.txt" "$WS_FCC/writable/lock-fcc.txt"
printf 'writable modified\n' >"$WS_P4/writable/lock-p4.txt"
printf 'writable modified\n' >"$WS_FCC/writable/lock-fcc.txt"
require_ok_as "$PLAIN" "$CLIENT_P4" "$WS_P4" "p4 edit writable for submit" edit //depot/writable/lock-p4.txt
require_ok_as "$PLAIN" "$CLIENT_FCC" "$WS_FCC" "fcc edit writable for submit" edit //depot/writable/lock-fcc.txt
run_action "submit on write-granted path allowed" allowed plain submit -d "authz allowed submit"

run_action "integrate =branch denied" denied plain \
    integrate -b "$BRANCH_DENY" integdest/public.txt
run_action "integrate allowed control" allowed plain \
    integrate -b "$BRANCH_ALLOW" integdest2/writable-item.txt
run_action "revert integrate" allowed plain revert //...

echo "parity-authz: spec ownership"
run_action "delete super label denied" denied plain label -d "$LABEL_SUPER"
run_action "delete own label allowed" allowed plain label -d "authz-label-plain-@SIDE@-$RUN_TAG"
run_action "delete super branch denied" denied plain branch -d "$BRANCH_SUPER"
run_action "delete own branch allowed" allowed plain branch -d "authz-branch-plain-@SIDE@-$RUN_TAG"
run_action "delete super client denied" denied plain client -d "$CLIENT_SUPER"
run_action "delete other own client allowed" allowed plain client -d @DUPCLIENT@
run_action "delete super pending change denied" denied plain change -d "$CHANGE_SUPER"
run_action "delete own pending change allowed" allowed plain change -d @CHANGELIST@
run_action "delete super shelf denied" denied plain shelve -d -c "$CHANGE_SUPER"

echo "parity-authz: counters, keys, and admin restrictions"
run_compare "counter read as plain" 0 plain counter "$COUNTER"
run_action "counter set as plain denied" denied plain counter "$COUNTER" 41
run_action "counter set as super" allowed super counter "$COUNTER" 41
run_compare "counter read as super" 0 super counter -f "$COUNTER"
run_action "key set as plain denied" denied plain key "$KEY" keyvalue
run_action "key set as super" allowed super key "$KEY" keyvalue
run_compare "key read as super" 0 super key "$KEY"
run_action "key delete as plain denied" denied plain key -d "$KEY"
run_action "key delete as super" allowed super key -d "$KEY"
run_compare "verify as super" 0 super verify '//depot/public/public.txt'
run_action "verify as plain denied" denied plain verify '//depot/public/public.txt'
run_action "dbstat as plain denied" denied plain dbstat -a
run_compare "dbstat as super" 0 super dbstat -a
run_action "configure set as plain denied" denied plain configure set authzProbe=1
run_action "trigger spec edit as plain denied" denied plain triggers -i <"/dev/null"
run_action "protect edit as plain denied" denied plain protect -i <"/dev/null"
run_action "group delete as plain denied" denied plain group -d "$GROUP_MEMBER"
run_action "monitor show as plain" allowed plain monitor show
run_action "monitor show -a as plain denied" denied plain monitor show -a
run_action "monitor clear as plain denied" denied plain monitor clear

# ---------------------------------------------------------------------------
# Summary
# ---------------------------------------------------------------------------

echo
printf 'parity-authz: %d passed, %d failed, %d total\n' "$PASSED" "$FAILED" "$TOTAL"
if ((FAILED > 0)); then
    printf 'parity-authz: failing cases:'
    printf ' %s' "${FAILED_NAMES[@]}"
    echo
    exit 1
fi
exit 0
