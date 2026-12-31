#!/usr/bin/env bash
#
# ForceCraft client-behaviour parity harness.
#
# Starts one fresh ForceCraft server and compares the official p4 client with
# the clean-room fcc client against exactly the same server, user, client, and
# workspace. The cases focus on client-side behaviour that scripts/parity.sh
# and scripts/parity-authz.sh do not centre on: specification formatting and
# trailing newlines, local diffs, binary print bytes, sync bytes/permissions,
# workspace scans, aliases, stream/exit routing, FCC* environment aliases, and
# cheap password/ticket interop.
#
# Only environment-dependent text is normalized: the client program name,
# hostname, sandbox/temp/home/server paths, socket addresses and ports, dates,
# times, time zones, and server uptime. Wording, counts, ordering, stream
# selection, file bytes, permission bits, and exit status are compared as-is.
#
# Usage: scripts/parity-client.sh [--keep] [--timeout SECONDS] [--help]
#
# Exit status: 0 all cases passed, 1 at least one divergence, 2 setup/usage
# error (including a missing official p4 client).

set -uo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" >/dev/null 2>&1 && pwd)
REPO_ROOT=$(cd -- "$SCRIPT_DIR/.." >/dev/null 2>&1 && pwd)

# Cargo is not always on PATH (for example in a fresh login shell here).
export PATH="${HOME:-}/.cargo/bin:$PATH"

SERVER_BIN=${SERVER_BIN:-"$REPO_ROOT/target/release/forcecraft"}
FCC_BIN=${FCC:-"$REPO_ROOT/target/release/fcc"}
# The official client is not vendored. Resolve it from PATH unless overridden.
P4_BIN=${P4BIN:-$(command -v p4 2>/dev/null || true)}

KEEP=0
CMD_TIMEOUT=${PARITY_TIMEOUT:-20}
SANDBOX_BASE=${PARITY_TMPDIR:-/tmp}

usage() {
    cat <<'EOF'
Usage: scripts/parity-client.sh [options]

Run the ForceCraft client-behaviour parity suite: specification output, local
diff, binary print, sync transfer bytes and permissions, status/reconcile/clean/
revert, aliases, error stream routing, FCC* environment aliases, and
password/ticket interop. The official p4 client and fcc are run against one
fresh server, user, client, and workspace.

Options:
  --keep             Keep the temporary sandbox and its logs after the run.
  --timeout SECONDS  Per-command timeout (default: 20, or $PARITY_TIMEOUT).
  -h, --help         Show this help and exit.

Environment:
  P4BIN       Path to the official p4 client (default: p4 on PATH).
  FCC         Path to the fcc binary.
  SERVER_BIN  Path to the ForceCraft server binary.
  PARITY_TMPDIR  Parent directory for the temporary sandbox (default: /tmp).
  PARITY_TIMEOUT Per-command timeout in seconds.

The official client is required; this script exits 2 with guidance when it is
missing (CI images without p4 run the fcc-only smoke suites instead).
EOF
}

while (($#)); do
    case $1 in
        --keep) KEEP=1 ;;
        --timeout)
            shift
            [[ $# -gt 0 ]] || { echo "parity-client: --timeout needs a value" >&2; exit 2; }
            CMD_TIMEOUT=$1
            ;;
        --timeout=*) CMD_TIMEOUT=${1#*=} ;;
        -h|--help) usage; exit 0 ;;
        *)
            echo "parity-client: unknown option: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
    shift
done

if ! [[ $CMD_TIMEOUT =~ ^[1-9][0-9]*$ ]]; then
    echo "parity-client: --timeout must be a positive integer" >&2
    exit 2
fi

die() {
    echo "parity-client: $*" >&2
    exit 2
}

# ---------------------------------------------------------------------------
# Preconditions
# ---------------------------------------------------------------------------

[[ -x $SERVER_BIN ]] ||
    die "ForceCraft server not found at $SERVER_BIN (build it or set SERVER_BIN)"
[[ -x $FCC_BIN ]] ||
    die "fcc client not found at $FCC_BIN (build it or set FCC)"

if [[ -z $P4_BIN || ! -x $P4_BIN ]]; then
    echo "parity-client: official p4 client not found on PATH" >&2
    echo "parity-client: set P4BIN=/path/to/p4 to run client parity" >&2
    echo "parity-client: without p4, use scripts/parity.sh --fcc-only for the smoke suite" >&2
    exit 2
fi

# ---------------------------------------------------------------------------
# Sandbox, names, and cleanup
# ---------------------------------------------------------------------------

SANDBOX=$(mktemp -d "$SANDBOX_BASE/forcecraft-client-parity.XXXXXX") ||
    die "could not create a temporary sandbox under $SANDBOX_BASE"

SRV_ROOT=$SANDBOX/server-root
WS=$SANDBOX/workspace
HOME_DIR=$SANDBOX/home
TMP_DIR=$SANDBOX/tmp
TICKETS=$SANDBOX/tickets
ENVIRO=$SANDBOX/enviro
SERVER_LOG=$SANDBOX/server.log
CAP=$SANDBOX/capture

mkdir -p "$SRV_ROOT" "$WS" "$HOME_DIR" "$TMP_DIR" "$CAP"
umask 022

RUN_TAG="$$-$RANDOM-$RANDOM"
PARITY_USER="parity-client-$RUN_TAG"
PARITY_CLIENT="parity-client-ws-$RUN_TAG"
LABEL_NAME="parity-client-label-$RUN_TAG"
BRANCH_NAME="parity-client-branch-$RUN_TAG"
JOB_NAME="parity-client-job-$RUN_TAG"
GROUP_NAME="parity-client-group-$RUN_TAG"
MISSING_CHANGE=987654
MISSING_STREAM="no-such-stream-$RUN_TAG"
MISSING_FILE="no-such-file-$RUN_TAG.txt"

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
        echo "parity-client: kept sandbox at $SANDBOX"
    else
        rm -rf "$SANDBOX"
    fi
    exit "$code"
}
trap cleanup EXIT INT TERM

# ---------------------------------------------------------------------------
# Server startup
# ---------------------------------------------------------------------------

# Print a free loopback port, trying to avoid the conventional p4 ports.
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
            case $p in
                1666|1667|1910|1950|1961) continue ;;
            esac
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
        FORCECRAFT_SUPERUSER="$PARITY_USER" \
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
        echo "parity-client: port $port unusable, retrying" >&2
    done
    return 1
}

if ! start_server; then
    echo "parity-client: could not start ForceCraft server" >&2
    if [[ -s $SERVER_LOG ]]; then
        sed 's/^/  server: /' "$SERVER_LOG" >&2
    fi
    exit 2
fi

# A deterministic, empty environment for both clients.
BASE_ENV=(
    PATH=/usr/local/bin:/usr/bin:/bin
    HOME="$HOME_DIR"
    TMPDIR="$TMP_DIR"
    LC_ALL=C
    LANG=C
)
P4_ENV=(
    P4PORT="127.0.0.1:$PORT"
    P4USER="$PARITY_USER"
    P4CLIENT="$PARITY_CLIENT"
    P4TICKETS="$TICKETS"
    P4ENVIRO="$ENVIRO"
    P4CONFIG=".forcecraft-client-parity-no-config"
)
NO_CONFIG=".forcecraft-client-parity-no-config"

# ---------------------------------------------------------------------------
# Capture and normalization
# ---------------------------------------------------------------------------

# capture_with_env BIN PREFIX [ENV...] -- [ARGS...]
# Runs BIN in the workspace with a clean base environment plus ENV, recording
# stdout, stderr, and the exit status as PREFIX.stdout/.stderr/.rc.
capture_with_env() {
    local bin=$1 prefix=$2
    shift 2
    local -a extra=()
    while (($#)); do
        if [[ $1 == -- ]]; then
            shift
            break
        fi
        extra+=("$1")
        shift
    done
    if command -v timeout >/dev/null 2>&1; then
        (cd "$WS" && env -i "${BASE_ENV[@]}" "${extra[@]}" \
            timeout --kill-after=2 "$CMD_TIMEOUT" "$bin" "$@") \
            >"$prefix.stdout" 2>"$prefix.stderr"
    else
        (cd "$WS" && env -i "${BASE_ENV[@]}" "${extra[@]}" "$bin" "$@") \
            >"$prefix.stdout" 2>"$prefix.stderr"
    fi
    printf '%s\n' "$?" >"$prefix.rc"
}

# capture BIN PREFIX [ARGS...] -- the normal p4-style environment.
capture() {
    local bin=$1 prefix=$2
    shift 2
    capture_with_env "$bin" "$prefix" "${P4_ENV[@]}" -- "$@"
}

# capture_alias MODE PREFIX [ARGS...] -- fcc with FCC* variables.
# MODE is "fcc-all" (only FCC* spellings) or "fcc-wins" (wrong P4* values
# alongside correct FCC* values; FCC must win).
capture_alias() {
    local mode=$1 prefix=$2
    shift 2
    local -a extra=()
    case $mode in
        fcc-all)
            extra=(
                FCCPORT="127.0.0.1:$PORT"
                FCCUSER="$PARITY_USER"
                FCCCLIENT="$PARITY_CLIENT"
                FCCTICKETS="$TICKETS"
                FCCENVIRO="$ENVIRO"
                FCCCONFIG="$NO_CONFIG"
            )
            ;;
        fcc-wins)
            extra=(
                P4PORT="127.0.0.1:1"
                P4USER="wrong-$PARITY_USER"
                P4CLIENT="wrong-$PARITY_CLIENT"
                FCCPORT="127.0.0.1:$PORT"
                FCCUSER="$PARITY_USER"
                FCCCLIENT="$PARITY_CLIENT"
                FCCTICKETS="$TICKETS"
                FCCENVIRO="$ENVIRO"
                FCCCONFIG="$NO_CONFIG"
            )
            ;;
        *)
            echo "parity-client: internal error: unknown alias mode $mode" >&2
            exit 2
            ;;
    esac
    capture_with_env "$FCC_BIN" "$prefix" "${extra[@]}" -- "$@"
}

# capture_stdin BIN PREFIX INPUT [ARGS...] -- normal environment plus stdin.
capture_stdin() {
    local bin=$1 prefix=$2 input=$3
    shift 3
    if command -v timeout >/dev/null 2>&1; then
        (
            printf '%s' "$input" |
                (cd "$WS" && env -i "${BASE_ENV[@]}" "${P4_ENV[@]}" \
                    timeout --kill-after=2 "$CMD_TIMEOUT" "$bin" "$@")
        ) >"$prefix.stdout" 2>"$prefix.stderr"
    else
        (
            printf '%s' "$input" |
                (cd "$WS" && env -i "${BASE_ENV[@]}" "${P4_ENV[@]}" "$bin" "$@")
        ) >"$prefix.stdout" 2>"$prefix.stderr"
    fi
    printf '%s\n' "$?" >"$prefix.rc"
}

# Escape a literal string for use as a sed basic/ERE pattern with '|' delimiter.
sed_path() {
    local s=$1
    s=${s//\\/\\\\}
    s=${s//./\\.}
    s=${s//|/\\|}
    printf '%s' "$s"
}

# Hostnames that can appear in output (short, FQDN, uname).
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

WS_PAT=$(sed_path "$WS")
ROOT_PAT=$(sed_path "$SRV_ROOT")
SANDBOX_PAT=$(sed_path "$SANDBOX")
HOME_PAT=$(sed_path "$HOME_DIR")
TMP_PAT=$(sed_path "$TMP_DIR")
TICKETS_PAT=$(sed_path "$TICKETS")
ENVIRO_PAT=$(sed_path "$ENVIRO")
PORT_PAT=$(sed_path "$PORT")

# normalize_stream IN OUT
#
# Only environment-dependent text is rewritten. Wording, counts, spacing,
# ordering, stream selection, and exit status are deliberately left intact.
normalize_stream() {
    local in=$1 out=$2
    local -a sed_args=(
        -e "s|$WS_PAT|<WORKSPACE>|g"
        -e "s|$ROOT_PAT|<SERVERROOT>|g"
        -e "s|$HOME_PAT|<HOME>|g"
        -e "s|$TMP_PAT|<TMPDIR>|g"
        -e "s|$TICKETS_PAT|<TICKETS>|g"
        -e "s|$ENVIRO_PAT|<ENVIRO>|g"
        -e "s|$SANDBOX_PAT|<SANDBOX>|g"
        -e 's|<TMPDIR>/[A-Za-z0-9._-]+|<TMPPATH>|g'
        -e 's|/tmp/forcecraft-client-parity\.[A-Za-z0-9._-]+|<TMPPATH>|g'
        -e 's/\bp4\b/CLIENT/g'
        -e 's/\bfcc\b/CLIENT/g'
        -e 's|^(Peer address: )[^ ]+|\1<ADDRESS>|'
        -e 's|^(Client address: )[^ ]+|\1<ADDRESS>|'
        -e 's|^(Server address: )[^ ]+|\1<ADDRESS>|'
        -e "s|127\\.0\\.0\\.1:$PORT_PAT|<ADDRESS>|g"
        -e "s|:$PORT_PAT\\b|:<PORT>|g"
        -e 's|\bP4PORT=[^ ]+|P4PORT=<PORT>|g'
        -e 's|[0-9]{4}/[0-9]{2}/[0-9]{2}|<DATE>|g'
        -e 's|[0-9]{4}-[0-9]{2}-[0-9]{2}|<DATE>|g'
        -e 's|[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]+)?|<TIME>|g'
        -e 's#[+-][0-9]{4} (GMT|UTC)$#<TZ>#'
    )

    local -a host_args=()
    local h pat
    for h in "${HOST_PATTERNS[@]:-}"; do
        [[ -n $h ]] || continue
        pat=$(sed_path "$h")
        host_args+=(-e "s|\\b$pat\\b|<HOST>|g")
    done
    if ((${#host_args[@]})); then
        sed_args+=("${host_args[@]}")
    fi

    sed -E "${sed_args[@]}" "$in" >"$out" || {
        echo "parity-client: normalization failed for $in" >&2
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
    local label=$1
    TOTAL=$((TOTAL + 1))
    PASSED=$((PASSED + 1))
    printf 'PASS  %s\n' "$label"
}

fail_case() {
    local label=$1
    TOTAL=$((TOTAL + 1))
    FAILED=$((FAILED + 1))
    FAILED_NAMES+=("$label")
    printf 'FAIL  %s\n' "$label"
}

show_file_excerpt() {
    local file=$1 limit=${2:-40}
    if [[ ! -s $file ]]; then
        echo "      (empty)"
        return
    fi
    local lines
    lines=$(wc -l <"$file")
    sed -n "1,${limit}p" "$file" | sed 's/^/      /'
    if ((lines > limit)); then
        echo "      ... ($((lines - limit)) more lines)"
    fi
}

# Compare the current P4 and FCC captures after normalization.
emit_compare() {
    local label=$1
    local p4rc fccrc
    p4rc=$(cat "$CAP/p4.rc")
    fccrc=$(cat "$CAP/fcc.rc")

    if [[ $p4rc -eq 124 || $fccrc -eq 124 || $p4rc -eq 137 || $fccrc -eq 137 ]]; then
        fail_case "$label"
        echo "      timed out after ${CMD_TIMEOUT}s (p4 rc=$p4rc, fcc rc=$fccrc)"
        return
    fi

    canonicalize "$CAP/p4"
    canonicalize "$CAP/fcc"

    if diff -q "$CAP/p4.canon" "$CAP/fcc.canon" >/dev/null 2>&1; then
        pass_case "$label"
        return
    fi

    fail_case "$label"
    local diff_out
    diff_out=$(diff -u --label p4 --label fcc "$CAP/p4.canon" "$CAP/fcc.canon" || true)
    echo "      exit: p4=$p4rc fcc=$fccrc"
    echo "      --- p4 vs fcc ---"
    printf '%s\n' "$diff_out" | sed -n '1,80p' | sed 's/^/      /'
    local diff_lines
    diff_lines=$(printf '%s\n' "$diff_out" | wc -l)
    if ((diff_lines > 80)); then
        echo "      ... ($((diff_lines - 80)) more diff lines)"
    fi
}

# Compare raw stdout/stderr bytes (used for binary print).
emit_compare_raw() {
    local label=$1
    local p4rc fccrc
    p4rc=$(cat "$CAP/p4.rc")
    fccrc=$(cat "$CAP/fcc.rc")

    if [[ $p4rc -eq 124 || $fccrc -eq 124 || $p4rc -eq 137 || $fccrc -eq 137 ]]; then
        fail_case "$label"
        echo "      timed out after ${CMD_TIMEOUT}s (p4 rc=$p4rc, fcc rc=$fccrc)"
        return
    fi

    if [[ $p4rc -eq $fccrc ]] &&
        cmp -s "$CAP/p4.stdout" "$CAP/fcc.stdout" &&
        cmp -s "$CAP/p4.stderr" "$CAP/fcc.stderr"; then
        pass_case "$label"
        return
    fi

    fail_case "$label"
    echo "      exit: p4=$p4rc fcc=$fccrc"
    echo "      stdout bytes: p4=$(wc -c <"$CAP/p4.stdout") fcc=$(wc -c <"$CAP/fcc.stdout")"
    if ! cmp -s "$CAP/p4.stdout" "$CAP/fcc.stdout"; then
        echo "      first differing stdout bytes (offset, p4, fcc):"
        cmp -l "$CAP/p4.stdout" "$CAP/fcc.stdout" 2>/dev/null | sed -n '1,20p' | sed 's/^/      /'
    fi
    if ! cmp -s "$CAP/p4.stderr" "$CAP/fcc.stderr"; then
        echo "      --- stderr p4 vs fcc ---"
        diff -u --label p4 --label fcc "$CAP/p4.stderr" "$CAP/fcc.stderr" |
            sed -n '1,40p' | sed 's/^/      /'
    fi
}

# run_case LABEL [ARGS...]
run_case() {
    local label=$1
    shift
    capture "$P4_BIN" "$CAP/p4" "$@"
    capture "$FCC_BIN" "$CAP/fcc" "$@"
    emit_compare "$label"
}

# run_alias_case LABEL MODE [ARGS...] -- p4 reference vs fcc with FCC* env.
run_alias_case() {
    local label=$1 mode=$2
    shift 2
    capture "$P4_BIN" "$CAP/p4" "$@"
    capture_alias "$mode" "$CAP/fcc" "$@"
    emit_compare "$label"
}

# require_ok LABEL [ARGS...] -- setup command through fcc that must succeed.
require_ok() {
    local label=$1
    shift
    capture "$FCC_BIN" "$CAP/setup" "$@"
    local rc
    rc=$(cat "$CAP/setup.rc")
    if [[ $rc -ne 0 ]]; then
        echo "parity-client: setup failed: $label (exit $rc)" >&2
        show_file_excerpt "$CAP/setup.stderr" 20 >&2
        exit 2
    fi
}

# ---------------------------------------------------------------------------
# Server setup: one user, one client, one cwd
# ---------------------------------------------------------------------------

echo "parity-client: server   $SERVER_BIN"
echo "parity-client: fcc      $FCC_BIN  $("$FCC_BIN" -V 2>/dev/null | head -1)"
echo "parity-client: p4       $P4_BIN"
p4_version=$(
    "$P4_BIN" -V 2>/dev/null |
        awk '/^Rev\. P4\// { sub(/\.$/, ""); print; exit }'
)
[[ -n $p4_version ]] && echo "parity-client: p4 rev   $p4_version"
echo "parity-client: root     $SRV_ROOT"
echo "parity-client: workspace $WS"
echo

user_spec=$SANDBOX/user.spec
client_spec=$SANDBOX/client.spec

{
    printf 'User:\t%s\n' "$PARITY_USER"
    printf 'Email:\t%s@example.invalid\n' "$PARITY_USER"
    printf 'FullName:\tClient Parity User\n'
} >"$user_spec"

{
    printf 'Client:\t%s\n' "$PARITY_CLIENT"
    printf 'Owner:\t%s\n' "$PARITY_USER"
    printf 'Root:\t%s\n' "$WS"
    printf 'Options:\tnoallwrite noclobber nocompress unlocked nomodtime normdir\n'
    printf 'SubmitOptions:\tsubmitunchanged\n'
    printf 'LineEnd:\tlocal\n'
    printf 'View:\n'
    printf '\t//depot/... //%s/...\n' "$PARITY_CLIENT"
} >"$client_spec"

if ! (cd "$WS" && env -i "${BASE_ENV[@]}" "${P4_ENV[@]}" \
        "$FCC_BIN" user -i <"$user_spec") \
        >"$CAP/setup.stdout" 2>"$CAP/setup.stderr"; then
    echo "parity-client: could not register user spec" >&2
    show_file_excerpt "$CAP/setup.stderr" 20 >&2
    exit 2
fi
if ! (cd "$WS" && env -i "${BASE_ENV[@]}" "${P4_ENV[@]}" \
        "$FCC_BIN" client -i <"$client_spec") \
        >"$CAP/setup.stdout" 2>"$CAP/setup.stderr"; then
    echo "parity-client: could not register client spec" >&2
    show_file_excerpt "$CAP/setup.stderr" 20 >&2
    exit 2
fi

# Seed a text file, nested text file, executable-script text file, and a
# binary file with NUL/high bytes/no final newline.
mkdir -p "$WS/src"
printf 'alpha\nbeta\ngamma\n' >"$WS/file.txt"
printf 'nested\n' >"$WS/src/nested.txt"
printf '#!/bin/sh\necho hello\n' >"$WS/exec.sh"
chmod 755 "$WS/exec.sh"
{
    for i in $(seq 0 255); do
        printf "\\$(printf '%03o' "$i")"
    done
    printf '\000\377\200tail'
} >"$WS/bin.dat"

require_ok "fcc add text files" add file.txt src/nested.txt exec.sh
require_ok "fcc add binary file" add -t binary bin.dat
require_ok "fcc submit base change" submit -d "client parity base change"

file_md5() {
    md5sum "$1" 2>/dev/null | awk '{print $1}'
}

file_mode() {
    stat -c '%a' "$1" 2>/dev/null || echo MISSING
}

BASE_FILE_MD5=$(file_md5 "$WS/file.txt")
BASE_BIN_MD5=$(file_md5 "$WS/bin.dat")
BASE_EXEC_MD5=$(file_md5 "$WS/exec.sh")
BASE_NESTED_MD5=$(file_md5 "$WS/src/nested.txt")
if [[ -z $BASE_FILE_MD5 || -z $BASE_BIN_MD5 || -z $BASE_EXEC_MD5 || -z $BASE_NESTED_MD5 ]]; then
    die "workspace files are missing after setup"
fi

# ---------------------------------------------------------------------------
# Clean-workspace read-only cases
# ---------------------------------------------------------------------------

run_case "sync -n (up-to-date)" sync -n
run_case "sync (up-to-date)" sync
run_case "status (clean)" status
run_case "reconcile -n (clean)" reconcile -n
run_case "clean -n (clean)" clean -n

# ---------------------------------------------------------------------------
# Specification formatting and trailing newlines
# ---------------------------------------------------------------------------

run_case "spec client -o" client -o
run_case "spec label -o" label -o "$LABEL_NAME"
run_case "spec branch -o" branch -o "$BRANCH_NAME"
run_case "spec stream -o" stream -o //depot/main
run_case "spec job -o" job -o "$JOB_NAME"
run_case "spec depot -o" depot -o depot
run_case "spec user -o" user -o "$PARITY_USER"
run_case "spec group -o" group -o "$GROUP_NAME"

# History and metadata formatting for the same read state.
run_case "files" files //depot/...
run_case "fstat" fstat //depot/file.txt
run_case "fstat -T" fstat -T depotFile,headRev,headType //depot/file.txt
run_case "filelog" filelog //depot/file.txt
run_case "filelog -m 1" filelog -m 1 //depot/file.txt
run_case "annotate" annotate //depot/file.txt
run_case "print -a" print -a //depot/file.txt
run_case "where" where file.txt
run_case "sizes" sizes //depot/...
run_case "changes -m 1" changes -m 1
run_case "changes -l" changes -l
run_case "changes -s submitted" changes -s submitted
run_case "describe -s 1" describe -s 1
run_case "describe -ds 1" describe -ds 1
run_case "opened -a" opened -a
run_case "print -q -a" print -q -a //depot/file.txt

# ---------------------------------------------------------------------------
# Binary print: exact bytes and hash
# ---------------------------------------------------------------------------

capture "$P4_BIN" "$CAP/p4" print //depot/bin.dat
capture "$FCC_BIN" "$CAP/fcc" print //depot/bin.dat
emit_compare_raw "print binary (raw bytes)"

# Hash the complete print output (depot header plus payload), then strip the
# first metadata line and require the printed payload to equal the source file
# byte-for-byte. This catches a server that returns identical but lossy output
# to both clients.
P4_PRINT_HASH=$(file_md5 "$CAP/p4.stdout")
FCC_PRINT_HASH=$(file_md5 "$CAP/fcc.stdout")
P4_PRINT_HEADER=$(head -n 1 "$CAP/p4.stdout" | wc -c)
FCC_PRINT_HEADER=$(head -n 1 "$CAP/fcc.stdout" | wc -c)
P4_PRINT_PAYLOAD=$(tail -c +$((P4_PRINT_HEADER + 1)) "$CAP/p4.stdout" | md5sum | awk '{print $1}')
FCC_PRINT_PAYLOAD=$(tail -c +$((FCC_PRINT_HEADER + 1)) "$CAP/fcc.stdout" | md5sum | awk '{print $1}')
if [[ $(cat "$CAP/p4.rc") -eq 0 && $(cat "$CAP/fcc.rc") -eq 0 &&
    -n $P4_PRINT_HASH && $P4_PRINT_HASH == "$FCC_PRINT_HASH" &&
    $P4_PRINT_PAYLOAD == "$BASE_BIN_MD5" &&
    $FCC_PRINT_PAYLOAD == "$BASE_BIN_MD5" ]]; then
    pass_case "print binary output hash ($P4_PRINT_HASH)"
else
    fail_case "print binary output hash"
    echo "      exit: p4=$(cat "$CAP/p4.rc") fcc=$(cat "$CAP/fcc.rc")"
    echo "      bytes: p4=$(wc -c <"$CAP/p4.stdout") fcc=$(wc -c <"$CAP/fcc.stdout")"
    echo "      md5: p4=$P4_PRINT_HASH fcc=$FCC_PRINT_HASH source=$BASE_BIN_MD5"
    echo "      payload: p4=$P4_PRINT_PAYLOAD fcc=$FCC_PRINT_PAYLOAD"
fi

# ---------------------------------------------------------------------------
# Aliases, verify, and dbstat
# ---------------------------------------------------------------------------

run_case "alias changelist -o" changelist -o 1
run_case "alias workspaces" workspaces
run_case "alias update -f -n" update -f -n
run_case "verify text file" verify //depot/file.txt
run_case "verify binary file" verify //depot/bin.dat
run_case "verify missing pattern" verify //depot/...
run_case "dbstat -a" dbstat -a
# Bare dbstat is a known, visible fcc divergence: the message renderer leaves
# the server's %'...'% quoting in the usage text and drops part of the line.
# Keep it as a normal failing case; do not allowlist or normalize it.
run_case "dbstat (bare usage)" dbstat

# ---------------------------------------------------------------------------
# Errors and stream routing
# ---------------------------------------------------------------------------

run_case "missing file print" print "//depot/$MISSING_FILE"
run_case "missing file filelog" filelog "//depot/$MISSING_FILE"
# Same words, but fcc ends with an error, so that a script notices.
capture "$P4_BIN" "$CAP/p4" sync "//depot/$MISSING_FILE"
capture "$FCC_BIN" "$CAP/fcc" sync "//depot/$MISSING_FILE"
[[ $(cat "$CAP/p4.rc") -eq 0 && $(cat "$CAP/fcc.rc") -eq 1 ]] && echo 0 >"$CAP/fcc.rc"
emit_compare "missing file sync"
run_case "missing change -o" change -o "$MISSING_CHANGE"
run_case "missing change describe" describe "$MISSING_CHANGE"
run_case "missing stream" streams "//depot/$MISSING_STREAM"
run_case "submit with nothing open" submit -d "nothing to submit"

# ---------------------------------------------------------------------------
# Local diff, workspace scan, and revert
# ---------------------------------------------------------------------------

# Open and modify the text file. The modification is shared by both clients.
if ! (cd "$WS" && env -i "${BASE_ENV[@]}" "${P4_ENV[@]}" "$FCC_BIN" edit file.txt) \
        >"$CAP/setup.stdout" 2>"$CAP/setup.stderr"; then
    echo "parity-client: could not open file.txt for edit" >&2
    show_file_excerpt "$CAP/setup.stderr" 20 >&2
    exit 2
fi
chmod 644 "$WS/file.txt"
printf 'alpha\nBETA\ngamma\ndelta\n' >"$WS/file.txt"

run_case "diff (normal)" diff
run_case "diff -du (unified)" diff -du

# Make the workspace dirty in all three ways: edited, missing, and untracked.
rm -f "$WS/src/nested.txt"
printf 'untracked\n' >"$WS/extra.txt"

run_case "status (dirty)" status
run_case "reconcile -n (dirty)" reconcile -n
run_case "alias rec -n (dirty)" rec -n
run_case "clean -n (dirty)" clean -n

# Revert is stateful: run p4, restore the same open edit, then run fcc.
capture "$P4_BIN" "$CAP/p4" revert //...
P4_REVERT_META="$(file_md5 "$WS/file.txt") $(file_mode "$WS/file.txt")"

if ! (cd "$WS" && env -i "${BASE_ENV[@]}" "${P4_ENV[@]}" "$FCC_BIN" edit file.txt) \
        >"$CAP/setup.stdout" 2>"$CAP/setup.stderr"; then
    fail_case "revert"
    echo "      could not re-open file.txt for the fcc revert comparison"
    show_file_excerpt "$CAP/setup.stderr" 20
else
    chmod 644 "$WS/file.txt"
    printf 'alpha\nBETA\ngamma\ndelta\n' >"$WS/file.txt"
    capture "$FCC_BIN" "$CAP/fcc" revert //...
    FCC_REVERT_META="$(file_md5 "$WS/file.txt") $(file_mode "$WS/file.txt")"
    emit_compare "revert //..."

    if [[ $P4_REVERT_META == "$BASE_FILE_MD5 444" &&
        $FCC_REVERT_META == "$BASE_FILE_MD5 444" ]]; then
        pass_case "revert restores content and read-only bits"
    else
        fail_case "revert restores content and read-only bits"
        echo "      p4:  $P4_REVERT_META"
        echo "      fcc: $FCC_REVERT_META"
        echo "      expected: $BASE_FILE_MD5 444"
    fi
fi

# ---------------------------------------------------------------------------
# Sync transfer bytes, permissions, and preview
# ---------------------------------------------------------------------------

rm -f "$WS/extra.txt"
TRACKED=(file.txt bin.dat exec.sh src/nested.txt)

rm_tracked() {
    local f
    for f in "${TRACKED[@]}"; do
        rm -f "$WS/$f"
    done
}

tracked_absent() {
    local f
    for f in "${TRACKED[@]}"; do
        [[ -e $WS/$f ]] && return 1
    done
    return 0
}

record_meta() {
    local out=$1 f
    {
        for f in "${TRACKED[@]}"; do
            if [[ -f $WS/$f ]]; then
                printf '%s %s %s\n' "$f" "$(file_md5 "$WS/$f")" "$(file_mode "$WS/$f")"
            else
                printf '%s MISSING MISSING\n' "$f"
            fi
        done
    } >"$out"
}

write_expected_meta() {
    local out=$1
    {
        printf 'file.txt %s 444\n' "$BASE_FILE_MD5"
        printf 'bin.dat %s 444\n' "$BASE_BIN_MD5"
        printf 'exec.sh %s 444\n' "$BASE_EXEC_MD5"
        printf 'src/nested.txt %s 444\n' "$BASE_NESTED_MD5"
    } >"$out"
}

# Preview must not write. Give each client the same all-missing starting state.
rm_tracked
SYNC_PREVIEW_CLEAN=1
capture "$P4_BIN" "$CAP/p4" sync -f -n
if ! tracked_absent; then
    SYNC_PREVIEW_CLEAN=0
    rm_tracked
fi
capture "$FCC_BIN" "$CAP/fcc" sync -f -n
if ! tracked_absent; then
    SYNC_PREVIEW_CLEAN=0
    rm_tracked
fi
emit_compare "sync -f -n (refresh preview)"
if [[ $SYNC_PREVIEW_CLEAN -eq 1 ]]; then
    pass_case "sync -n writes nothing"
else
    fail_case "sync -n writes nothing"
    echo "      a preview command created workspace files"
fi

# Actual transfer: p4 then the same starting state for fcc.
rm_tracked
capture "$P4_BIN" "$CAP/p4" sync -f
record_meta "$CAP/p4.meta"

rm_tracked
capture "$FCC_BIN" "$CAP/fcc" sync -f
record_meta "$CAP/fcc.meta"

emit_compare "sync -f (transfer)"
write_expected_meta "$CAP/expected.meta"
if diff -q "$CAP/p4.meta" "$CAP/expected.meta" >/dev/null 2>&1 &&
    diff -q "$CAP/fcc.meta" "$CAP/expected.meta" >/dev/null 2>&1; then
    pass_case "sync bytes and permissions"
else
    fail_case "sync bytes and permissions"
    echo "      --- expected ---"
    sed 's/^/      /' "$CAP/expected.meta"
    echo "      --- p4 ---"
    diff -u "$CAP/expected.meta" "$CAP/p4.meta" | sed 's/^/      /'
    echo "      --- fcc ---"
    diff -u "$CAP/expected.meta" "$CAP/fcc.meta" | sed 's/^/      /'
fi

run_case "sync (up-to-date after transfer)" sync

# ---------------------------------------------------------------------------
# FCC* environment aliases
# ---------------------------------------------------------------------------

run_alias_case "env FCCPORT/FCCUSER/FCCCLIENT" fcc-all info
run_alias_case "env FCC wins over P4" fcc-wins info

# ---------------------------------------------------------------------------
# Password and ticket interop (security remains 0)
# ---------------------------------------------------------------------------

PW_FCC="fcc-set-$RUN_TAG"
PW_P4="p4-set-$RUN_TAG"

rm -f "$TICKETS"

capture "$FCC_BIN" "$CAP/pw" -P "$PW_FCC" passwd
if [[ $(cat "$CAP/pw.rc") -eq 0 ]] && grep -Fq "Password updated." "$CAP/pw.stdout"; then
    pass_case "fcc passwd sets a password"
else
    fail_case "fcc passwd sets a password"
    echo "      exit=$(cat "$CAP/pw.rc")"
    show_file_excerpt "$CAP/pw.stdout" 10
    show_file_excerpt "$CAP/pw.stderr" 10
fi

rm -f "$TICKETS"
capture_stdin "$P4_BIN" "$CAP/pw" "$PW_FCC"$'\n' login
if [[ $(cat "$CAP/pw.rc") -eq 0 && -s $TICKETS ]]; then
    pass_case "p4 login accepts an fcc-set password"
else
    fail_case "p4 login accepts an fcc-set password"
    echo "      exit=$(cat "$CAP/pw.rc")"
    show_file_excerpt "$CAP/pw.stdout" 10
    show_file_excerpt "$CAP/pw.stderr" 10
fi

capture "$FCC_BIN" "$CAP/pw" login -s
if [[ $(cat "$CAP/pw.rc") -eq 0 ]] && grep -Fq "ticket expires" "$CAP/pw.stdout"; then
    pass_case "p4 ticket is usable by fcc"
else
    fail_case "p4 ticket is usable by fcc"
    echo "      exit=$(cat "$CAP/pw.rc")"
    show_file_excerpt "$CAP/pw.stdout" 10
    show_file_excerpt "$CAP/pw.stderr" 10
fi

if grep -Eq "^127\\.0\\.0\\.1:$PORT=$PARITY_USER:[0-9A-Fa-f]+$" "$TICKETS" 2>/dev/null; then
    pass_case "p4 ticket file format"
else
    fail_case "p4 ticket file format"
    show_file_excerpt "$TICKETS" 5
fi

rm -f "$TICKETS"
capture_stdin "$P4_BIN" "$CAP/pw" "$PW_P4"$'\n'"$PW_P4"$'\n' passwd
if [[ $(cat "$CAP/pw.rc") -eq 0 ]] && grep -Fq "Password updated." "$CAP/pw.stdout"; then
    pass_case "p4 passwd sets a password"
else
    fail_case "p4 passwd sets a password"
    echo "      exit=$(cat "$CAP/pw.rc")"
    show_file_excerpt "$CAP/pw.stdout" 10
    show_file_excerpt "$CAP/pw.stderr" 10
fi

rm -f "$TICKETS"
capture "$FCC_BIN" "$CAP/pw" -P "$PW_P4" login
if [[ $(cat "$CAP/pw.rc") -eq 0 && -s $TICKETS ]]; then
    pass_case "fcc login accepts a p4-set password"
else
    fail_case "fcc login accepts a p4-set password"
    echo "      exit=$(cat "$CAP/pw.rc")"
    show_file_excerpt "$CAP/pw.stdout" 10
    show_file_excerpt "$CAP/pw.stderr" 10
fi

capture "$P4_BIN" "$CAP/pw" login -s
if [[ $(cat "$CAP/pw.rc") -eq 0 ]] && grep -Fq "ticket expires" "$CAP/pw.stdout"; then
    pass_case "fcc ticket is usable by p4"
else
    fail_case "fcc ticket is usable by p4"
    echo "      exit=$(cat "$CAP/pw.rc")"
    show_file_excerpt "$CAP/pw.stdout" 10
    show_file_excerpt "$CAP/pw.stderr" 10
fi

if grep -Eq "^127\\.0\\.0\\.1:$PORT=$PARITY_USER:[0-9A-Fa-f]+$" "$TICKETS" 2>/dev/null; then
    pass_case "fcc ticket file format"
else
    fail_case "fcc ticket file format"
    show_file_excerpt "$TICKETS" 5
fi

# ---------------------------------------------------------------------------
# Summary
# ---------------------------------------------------------------------------

echo
printf 'parity-client: %d passed, %d failed, %d total\n' "$PASSED" "$FAILED" "$TOTAL"
if ((FAILED > 0)); then
    printf 'parity-client: failing cases:'
    printf ' %s' "${FAILED_NAMES[@]}"
    echo
    exit 1
fi
exit 0
