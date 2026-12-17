#!/usr/bin/env bash
# heavy-build.sh — one limit on heavy cargo work for a whole machine, shared by every agent
# session, deploy and scheduled run on it. scripts/build-gate/install puts a copy at
# ~/.local/share/temet-work/build-gate.sh; build scripts source that copy, and the cargo wrapper
# (scripts/build-gate/cargo, installed as ~/.local/bin/cargo) sends plain cargo through it.
#
# Several agents building and testing whole workspaces at once can take a machine out of memory:
# on 5 Dec 2026 four sessions compiled together on a 46 GB machine, available memory fell to
# 1 GB and a deploy was killed before it finished. So every heavy build (check, clippy, build,
# test, nextest, bench, install) goes through this gate, as one of two classes:
#
#   work    an agent's or a person's build, a scheduled test run. Takes one of BUILD_GATE_SLOTS
#           slots (default one per 16 GB of memory, 1 to 4; a running deploy build counts as
#           one), and waits while they are all taken. It also waits to start while available
#           memory is under the floor (plus BUILD_GATE_START_MB, default 0), for at most
#           BUILD_GATE_MEMORY_WAIT seconds (600); after that it starts and is held back instead.
#           Waiting builds stand in one line: the first takes the next slot that frees, and a
#           build that comes later stands behind it.
#   deploy  a build that ships (BUILD_GATE_CLASS=deploy, or heavy_build_run deploy). Has a slot
#           of its own, so it never waits for work builds, only for another deploy build.
#
# Slots are flock(2) locks in BUILD_GATE_DIR (default ~/.cache/temet-work/build-gate), so a build
# that dies frees its slot. A build holding a slot exports BUILD_GATE_HELD; a cargo started inside
# it (nextest's builds, a build cache's cargo) runs without taking another slot.
#
# On Linux with a systemd user manager each build runs in a scope of its own: work builds in
# build-work.slice, deploy builds in build-deploy.slice, both under build.slice (the units in this
# folder; a deploy outweighs work builds 4:1 for CPU and I/O). While any build runs, a governor
# sets build-work.slice's MemoryHigh to what keeps available memory above the floor
# (BUILD_GATE_FLOOR_MB, default a twentieth of memory, at least 2048): the kernel reclaims and
# throttles work builds before the machine runs short (Claude Code 2.1.193 and later stops idle
# sessions' background shells under critical memory pressure), and never squeezes a deploy.
# Everywhere: nice 19 for work and 10 for deploy, an idle or lowest I/O class where ionice exists,
# and at most half the processors per build (BUILD_GATE_JOBS, else CARGO_BUILD_JOBS).
#
# BUILD_GATE=off starts a build at once, without a slot, the wait for memory or the job cap. It
# keeps the priority, the scope and the governor. BUILD_GATE_SLICE names the work slice; empty
# turns scopes and the governor off.

# cargo's built-in aliases b, c and t count as build, check and test. run and doc stay exempt: a
# run would hold its slot while the program runs. Cargo plugins that compile (nextest, insta,
# llvm-lines, sqlx, zigbuild) get the wrapper under their own names (cargo-plugin).
HEAVY_BUILD_SUBCOMMANDS=" check c clippy build b test t nextest bench install fix rustc "

# heavy_build_is_heavy <subcommand>: 0 for a subcommand that compiles.
heavy_build_is_heavy() {
    [[ "${HEAVY_BUILD_SUBCOMMANDS}" == *" ${1:-} "* ]]
}

# heavy_build_subcommand <cargo args…>: the cargo subcommand, past a +toolchain and the global
# options before it (-v, --locked, --config X, -C DIR, -Z FLAG, --color WHEN).
heavy_build_subcommand() {
    local skip=0 a
    for a in "$@"; do
        if (( skip )); then skip=0; continue; fi
        case "$a" in
            --config | -C | -Z | --color) skip=1 ;;
            +* | -*) ;;
            *) printf '%s\n' "$a"; return 0 ;;
        esac
    done
    printf '\n'
}

heavy_build_cpus() {
    local n
    n="$(getconf _NPROCESSORS_ONLN 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 2)"
    [[ "${n}" =~ ^[0-9]+$ ]] || n=2
    printf '%s\n' "${n}"
}

# heavy_build_jobs: BUILD_GATE_JOBS, else CARGO_BUILD_JOBS, else half the processors (at least 1).
heavy_build_jobs() {
    if [[ -n "${BUILD_GATE_JOBS:-}" ]]; then
        printf '%s\n' "${BUILD_GATE_JOBS}"
    elif [[ -n "${CARGO_BUILD_JOBS:-}" ]]; then
        printf '%s\n' "${CARGO_BUILD_JOBS}"
    else
        local half=$(( $(heavy_build_cpus) / 2 ))
        printf '%s\n' "$(( half > 0 ? half : 1 ))"
    fi
}

heavy_build_total_mb() {
    if [[ -r /proc/meminfo ]]; then
        awk '/^MemTotal:/ { printf "%d\n", $2 / 1024; exit }' /proc/meminfo
    else
        echo $(( $(sysctl -n hw.memsize 2>/dev/null || echo 8589934592) / 1048576 ))
    fi
}

# heavy_build_available_mb: memory the machine can hand out without swapping: MemAvailable on
# Linux; free, inactive, speculative and purgeable pages on macOS.
heavy_build_available_mb() {
    if [[ -r /proc/meminfo ]]; then
        awk '/^MemAvailable:/ { printf "%d\n", $2 / 1024; exit }' /proc/meminfo
    elif command -v vm_stat >/dev/null 2>&1; then
        vm_stat | awk '/page size of/ { ps = $8 } /^Pages free/ { f = $3 } /^Pages inactive/ { i = $3 }
            /^Pages speculative/ { s = $3 } /^Pages purgeable/ { p = $3 }
            END { printf "%d\n", (f + i + s + p) * ps / 1048576 }'
    else
        echo 1048576
    fi
}

# heavy_build_floor_mb: the available memory builds are held back to keep: BUILD_GATE_FLOOR_MB,
# else a twentieth of memory, at least 2048 MB. A machine running many agent sessions can sit near
# 3 GB available on 46 GB before any build, so a higher floor holds every build at its smallest.
heavy_build_floor_mb() {
    if [[ -n "${BUILD_GATE_FLOOR_MB:-}" ]]; then printf '%s\n' "${BUILD_GATE_FLOOR_MB}"; return 0; fi
    local f=$(( $(heavy_build_total_mb) / 20 ))
    printf '%s\n' "$(( f > 2048 ? f : 2048 ))"
}

heavy_build_slots() {
    if [[ -n "${BUILD_GATE_SLOTS:-}" ]]; then printf '%s\n' "${BUILD_GATE_SLOTS}"; return 0; fi
    local n=$(( $(heavy_build_total_mb) / 16384 ))
    (( n < 1 )) && n=1
    (( n > 4 )) && n=4
    printf '%s\n' "${n}"
}

# heavy_build_slice_for <class>: the slice a build of that class runs in, or nothing.
heavy_build_slice_for() {
    local work="${BUILD_GATE_SLICE-build-work.slice}"
    [[ -n "${work}" ]] || return 0
    if [[ "${1:-work}" == deploy ]]; then
        printf '%s\n' "${BUILD_GATE_DEPLOY_SLICE:-build-deploy.slice}"
    else
        printf '%s\n' "${work}"
    fi
}

heavy_build_has_user_manager() {
    [[ "$(uname -s)" == Linux ]] && command -v systemd-run >/dev/null 2>&1 \
        && [[ -n "${XDG_RUNTIME_DIR:-}" && -S "${XDG_RUNTIME_DIR}/systemd/private" ]]
}

# heavy_build_slice_prefix [class]: `systemd-run --user --scope` into the class's slice, one word
# per line, or nothing: off Linux, without a reachable user manager (ssh without a session, CI,
# containers), or when this process is already in that slice.
heavy_build_slice_prefix() {
    local slice
    slice="$(heavy_build_slice_for "${1:-work}")"
    [[ -n "${slice}" ]] && heavy_build_has_user_manager || return 0
    grep -q "/${slice}/" /proc/self/cgroup 2>/dev/null && return 0
    printf '%s\n' systemd-run --user --scope --quiet "--slice=${slice}" --
}

# heavy_build_priority [class]: the command prefix a heavy build runs under, one word per line.
heavy_build_priority() {
    local class="${1:-work}"
    heavy_build_slice_prefix "${class}"
    if [[ "${class}" == deploy ]]; then printf '%s\n' nice -n 10; else printf '%s\n' nice -n 19; fi
    if command -v ionice >/dev/null 2>&1; then
        if [[ "${class}" == deploy ]]; then printf '%s\n' ionice -c 2 -n 7; else printf '%s\n' ionice -c 3; fi
    fi
}

heavy_build_dir() {
    printf '%s\n' "${BUILD_GATE_DIR:-${HOME}/.cache/temet-work/build-gate}"
}

# heavy_build_flock <fd> try|wait: flock(2) on an open descriptor, through flock(1), else perl
# (macOS without Homebrew's flock). The lock belongs to the descriptor and outlives the helper.
heavy_build_flock() {
    if command -v flock >/dev/null 2>&1; then
        if [[ "$2" == try ]]; then flock -n "$1"; else flock "$1"; fi
    else
        perl -MFcntl=:flock -e 'open(my $f, ">&=", $ARGV[0]) or exit 2;
            exit(flock($f, $ARGV[1] eq "try" ? LOCK_EX | LOCK_NB : LOCK_EX) ? 0 : 1)' "$1" "$2"
    fi
}

# heavy_build_held <file>: 0 when some process holds the lock on <file>.
heavy_build_held() {
    [[ -e "$1" ]] || return 1
    local held=1
    exec 6<>"$1" || return 1
    heavy_build_flock 6 try || held=0
    exec 6>&-
    return "${held}"
}

# heavy_build_holders <dir>: one line per held slot: who holds it, for how long, running what.
heavy_build_holders() {
    local f pid since session cwd what now
    now="$(date +%s)"
    for f in "$1"/deploy "$1"/slot.*; do
        heavy_build_held "$f" || continue
        pid="" since="${now}" session="" cwd="" what=""
        IFS=$'\t' read -r pid since session cwd what < "$f" || true
        printf '  %s: pid %s for %ss, session %s, in %s: %s\n' "${f##*/}" "${pid:-?}" \
            "$(( now - ${since:-now} ))" "${session:-none}" "${cwd:-?}" "${what:-?}"
    done
    return 0
}

# heavy_build_wait_work <dir>: returns once fd 7 holds a work slot. The lock on <dir>/admit is
# the line: the first build in it holds it until it has a slot.
heavy_build_wait_work() {
    local dir="$1" slots floor need limit held i avail reason waited=0 mem_waited=0 said=-60
    slots="$(heavy_build_slots)"
    floor="$(heavy_build_floor_mb)"
    need=$(( floor + ${BUILD_GATE_START_MB:-0} ))
    limit="${BUILD_GATE_MEMORY_WAIT:-600}"
    exec 5<>"${dir}/admit"
    if ! heavy_build_flock 5 try; then
        echo "heavy-build: waiting in line behind another build for a slot on this machine. Running now:" >&2
        heavy_build_holders "${dir}" >&2
        heavy_build_flock 5 wait || true
    fi
    while :; do
        held=0
        heavy_build_held "${dir}/deploy" && held=1
        for (( i = 0; i < slots; i++ )); do
            heavy_build_held "${dir}/slot.${i}" && held=$(( held + 1 ))
        done
        avail="$(heavy_build_available_mb)"
        if (( held >= slots )); then
            reason="all ${slots} heavy-build slots on this machine are taken"
        elif (( avail < need && mem_waited < limit )); then
            reason="${avail} MB of memory is available and a build starts at ${need} MB"
            mem_waited=$(( mem_waited + 3 ))
        else
            for (( i = 0; i < slots; i++ )); do
                exec 7<>"${dir}/slot.${i}"
                if heavy_build_flock 7 try; then
                    exec 5>&-
                    HEAVY_BUILD_FILE="${dir}/slot.${i}"
                    (( mem_waited >= limit )) && echo "heavy-build: starting after ${limit}s with ${avail} MB available; this build is held back to keep $(heavy_build_floor_mb) MB free" >&2
                    return 0
                fi
                exec 7>&-
            done
            reason="the free slot was taken first"
        fi
        if (( waited - said >= 60 )); then
            if (( said < 0 )); then
                echo "heavy-build: waiting, ${reason}. Heavy builds on this machine take turns (temet-work's scripts/build-gate), and this one starts by itself. Running now:" >&2
                heavy_build_holders "${dir}" >&2
            else
                echo "heavy-build: still waiting after ${waited}s: ${reason}" >&2
            fi
            said="${waited}"
        fi
        sleep 3 5>&-
        waited=$(( waited + 3 ))
    done
}

heavy_build_can_govern() {
    [[ -n "$(heavy_build_slice_for work)" ]] && heavy_build_has_user_manager \
        && command -v systemctl >/dev/null 2>&1
}

# heavy_build_govern <pid>: while <pid> lives, keeps build-work.slice's MemoryHigh at what it
# uses plus what is available minus the floor and a cushion (BUILD_GATE_CUSHION_MB, 1024), 256 MB
# at least, so work builds give memory back before available memory falls under the floor. It
# lowers the limit at once and raises it lazily. On 5 Dec 2026 a deploy build growing 40 MB/s to
# 6.7 GB beside a work build took available memory under a 2403 MB floor for 65 of 285 s: aiming
# at the floor itself, the limit came down only after the floor was crossed, and reclaiming the
# work build into compressed swap took seconds more. A 1024 MB minimum had let a 5.4 GB deploy
# build take it 470 MB under for 26 s while the work builds sat at that minimum.
heavy_build_govern() {
    local watch="$1" slice floor total cg cur avail target high
    slice="$(heavy_build_slice_for work)"
    floor=$(( $(heavy_build_floor_mb) + ${BUILD_GATE_CUSHION_MB:-1024} ))
    total="$(heavy_build_total_mb)"
    while kill -0 "${watch}" 2>/dev/null; do
        cg="/sys/fs/cgroup$(systemctl --user show -p ControlGroup --value "${slice}" 2>/dev/null)"
        if [[ "${cg}" != /sys/fs/cgroup && -r "${cg}/memory.current" && -r "${cg}/memory.high" ]]; then
            cur=$(( $(cat "${cg}/memory.current") / 1048576 ))
            avail="$(heavy_build_available_mb)"
            target=$(( cur + avail - floor ))
            (( target < 256 )) && target=256
            (( target > total )) && target="${total}"
            high="$(cat "${cg}/memory.high")"
            if [[ "${high}" == max ]]; then high=$(( total * 2 )); else high=$(( high / 1048576 )); fi
            if (( target < high - 64 || target > high + 256 )); then
                systemctl --user set-property --runtime "${slice}" "MemoryHigh=${target}M" >/dev/null 2>&1
            fi
        fi
        sleep "${BUILD_GATE_GOVERN_SECS:-1}"
    done
}

# heavy_build_take_slot <class> [what]: waits for the class's slot and takes it on fd 7, and
# records who holds it. Returns 1 when the gate's folder cannot be used.
heavy_build_take_slot() {
    local class="${1:-work}" dir
    dir="$(heavy_build_dir)"
    mkdir -p "${dir}" 2>/dev/null || return 1
    if [[ "${class}" == deploy ]]; then
        exec 7<>"${dir}/deploy" || return 1
        if ! heavy_build_flock 7 try; then
            echo "heavy-build: another deploy build is running; this one starts when it ends:" >&2
            heavy_build_holders "${dir}" >&2
            heavy_build_flock 7 wait || { exec 7>&-; return 1; }
        fi
        HEAVY_BUILD_FILE="${dir}/deploy"
    else
        heavy_build_wait_work "${dir}"
    fi
    # No field may be empty: read with a tab IFS merges consecutive tabs.
    printf '%s\t%s\t%s\t%s\t%s\n' "$$" "$(date +%s)" "${BUILD_GATE_SESSION:-${CLAUDE_CODE_SESSION_ID:-none}}" \
        "${PWD}" "${2:-}" > "${HEAVY_BUILD_FILE}" 2>/dev/null || true
    return 0
}

# heavy_build_acquire <class> [what]: takes the class's slot (with BUILD_GATE=off, none), exports
# BUILD_GATE_HELD and starts the governor. Inside a held build it does nothing. It never fails: a
# gate that cannot work lets the build run.
heavy_build_acquire() {
    HEAVY_BUILD_MINE=""
    HEAVY_BUILD_GOVERNOR=""
    [[ -z "${BUILD_GATE_HELD:-}" ]] || return 0
    if [[ "${BUILD_GATE:-}" != off ]]; then heavy_build_take_slot "$@" || return 0; fi
    HEAVY_BUILD_MINE=1
    export BUILD_GATE_HELD="$$"
    if heavy_build_can_govern; then
        heavy_build_govern "$$" >/dev/null 2>&1 5>&- 6>&- 7>&- 9>&- &
        HEAVY_BUILD_GOVERNOR=$!
    fi
    return 0
}

# heavy_build_release: stops the governor and gives the slot back. A no-op without a slot.
heavy_build_release() {
    if [[ -n "${HEAVY_BUILD_GOVERNOR:-}" ]]; then
        kill "${HEAVY_BUILD_GOVERNOR}" 2>/dev/null || true
        HEAVY_BUILD_GOVERNOR=""
    fi
    [[ -n "${HEAVY_BUILD_MINE:-}" ]] || return 0
    exec 7>&-
    HEAVY_BUILD_MINE=""
    unset BUILD_GATE_HELD
    return 0
}

# heavy_build_run <class> <command…>: the command through the gate, at the class's priority, on
# the job cap (with BUILD_GATE=off, without the cap). Returns the command's status.
heavy_build_run() {
    local class="${1:-work}" status=0 word
    shift
    if [[ -n "${BUILD_GATE_HELD:-}" ]]; then
        "$@" || status=$?
        return "${status}"
    fi
    local prefix=()
    while IFS= read -r word; do prefix+=("${word}"); done < <(heavy_build_priority "${class}")
    [[ "${BUILD_GATE:-}" == off ]] || prefix+=(env "CARGO_BUILD_JOBS=$(heavy_build_jobs)")
    heavy_build_acquire "${class}" "$*"
    "${prefix[@]}" "$@" 5>&- 6>&- 7>&- || status=$?
    heavy_build_release
    return "${status}"
}
