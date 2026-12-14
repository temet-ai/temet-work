# Bash functions take the place of both engines and the readiness timer.
record() { printf '%s\n' "$*" >> calls; }
sleep() { record "sleep $*"; }
docker() { engine_call docker "$@"; }
podman() { engine_call podman "$@"; }
engine_call() {
    record "$1 $2"
    case "$2" in
        info) [[ $1 != docker || $CASE != podman ]] ;;
        container)
            if [[ $CASE == inspect ]]; then echo "engine failure WatchSecret" >&2; return 1; fi
            if [[ ! -e running ]]; then echo 'No such container: watch' >&2; return 1; fi
            printf '%s|%s|%s|%s|%s|%s\n' "$(cat running)" "$image" \
                '{"5432/tcp":[{"HostIp":"127.0.0.1","HostPort":"5544"}]}' \
                'volume:watch-data:/var/lib/postgresql' "${AUTH:-}" "${settings[*]}"
            ;;
        run|start)
            record "$*"
            echo true > running
            [[ $CASE != busy ]]
            ;;
        rm) command rm running ;;
        exec)
            case "$*" in
                *pg_isready*)
                    record "$*"
                    if [[ $CASE == timeout ]]; then return 1; fi
                    if [[ ! -e ready ]]; then touch ready; return 1; fi
                    ;;
                *psql*)
                    input=$(cat)
                    if [[ $input == SELECT\ rolname* ]]; then
                        record roles
                        if [[ $CASE == lost ]]; then echo temet_work; fi
                    else
                        record bootstrap
                        [[ $input == *'CREATE ROLE temet_work_read'* && $input == *'CREATE DATABASE'* &&
                           $input == *pg_stat_statements* && $input == *pg_trgm* && $CASE != bootstrap ]]
                    fi
                    ;;
                *) return 1 ;;
            esac
            ;;
        *) return 1 ;;
    esac
}
shift
source /dev/stdin
