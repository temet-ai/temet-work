#!/usr/bin/env bash
# Shared by the installed command (bash -s) and the repository's Docker fixture.
set -euo pipefail
umask 077
exec 3>&2 1>/dev/null 2>&1
fail() { printf 'database: %s\n' "$1" >&3; exit 1; }
trap 'fail "PostgreSQL setup failed. Check the engine and the permissions on the configuration directory."' ERR

name=${1:-}
port=${2:-}
[[ $name =~ ^[a-zA-Z0-9][a-zA-Z0-9_.-]*$ && $port =~ ^[1-9][0-9]{0,4}$ && $port -le 65535 ]] ||
    fail "Give a container name and port from 1 to 65535."
trust=false
flush=()
for flag in "${@:3}"; do
    case "$flag" in
        --trust) trust=true ;;
        --no-flush) flush=(-c fsync=off -c synchronous_commit=off -c full_page_writes=off) ;;
        *) fail "Unknown PostgreSQL setup option." ;;
    esac
done

image=postgres:19@sha256:4ea94de574c17f0372722806c949757050fbb1cd7648410fe45d6bba275cc00e
if docker info; then
    engine=docker
elif ! "$trust" && podman info; then
    engine=podman
    image="docker.io/library/postgres@${image#*@}"
else
    fail "Cannot reach a container engine. Start Docker or Podman and check access."
fi

# Inspect stopped containers too. Only a confirmed missing name permits creation.
# shellcheck disable=SC2016
format='{{.State.Running}}|{{.Config.Image}}|{{json .HostConfig.PortBindings}}|{{range .Mounts}}{{.Type}}:{{.Name}}:{{.Destination}}{{end}}|{{range .Config.Env}}{{if eq . "POSTGRES_HOST_AUTH_METHOD=trust"}}trust{{else if and (ge (len .) 18) (eq (slice . 0 18) "POSTGRES_PASSWORD=")}}password{{end}}{{end}}|{{range $i, $arg := .Config.Cmd}}{{if $i}} {{end}}{{$arg}}{{end}}'
settings=(-c shared_preload_libraries=pg_stat_statements -c max_connections=300 ${flush[@]+"${flush[@]}"})
if state=$("$engine" container inspect --format "$format" "$name" 2>&1); then
    IFS='|' read -r running actual ports volume auth command <<< "$state"
    expected='{"5432/tcp":[{"HostIp":"127.0.0.1","HostPort":"'"$port"'"}]}'
    expected_auth=password
    if "$trust"; then expected_auth=trust; fi
    [[ $actual == "$image" &&
        ${ports//HostIP/HostIp} == "$expected" && $volume == "volume:$name-data:/var/lib/postgresql" &&
        $auth == "$expected_auth" && $command == "${settings[*]}" ]] ||
        fail "Container settings conflict. Choose another --name or check the image, volume, port and authentication."
    case "$running" in
        true) ;;
        false) "$engine" start "$name" || fail "Cannot start the container. Check the port and engine logs." ;;
        *) fail "Cannot determine container state. Check the engine." ;;
    esac
else
    case "$state" in
        *"No such container:"*|*"No such object:"*|*"no such container"*|*"no container with name or ID"*) ;;
        *) fail "Cannot inspect the container. Check engine access." ;;
    esac
    if "$trust"; then
        auth=POSTGRES_HOST_AUTH_METHOD=trust
    else
        POSTGRES_PASSWORD=$(openssl rand -hex 24) || fail "Cannot make a password. Install OpenSSL."
        export POSTGRES_PASSWORD
        auth=POSTGRES_PASSWORD
    fi
    if ! "$engine" run -d --name "$name" --restart unless-stopped \
        -p "127.0.0.1:$port:5432" -v "$name-data:/var/lib/postgresql" -e "$auth" \
        "$image" "${settings[@]}"; then
        # A container that never started would refuse a retry on another port.
        "$engine" rm "$name" || true
        fail "Cannot start a new container. Check the image pull and that the port is free, or choose another --port."
    fi
    unset POSTGRES_PASSWORD
fi

deadline=$((SECONDS + 30))
for ((attempt=1; ; attempt++)); do
    if "$engine" exec "$name" pg_isready -q -t 1 -U postgres -h 127.0.0.1; then
        break
    fi
    (( attempt < 120 && SECONDS < deadline )) || fail "PostgreSQL did not become ready. Check the container logs."
    sleep 0.25
    (( SECONDS < deadline )) || fail "PostgreSQL did not become ready. Check the container logs."
done

sql() { "$engine" exec -i "$name" psql -X -qAt -v ON_ERROR_STOP=1 -U postgres -d postgres; }
writer=temet_work
reader=temet_work
if ! "$trust"; then
    dir="${XDG_CONFIG_HOME:-$HOME/.config}/temet-work/postgres/$name"
    [[ ! -L $dir ]] || fail "Check the role password directory. It must not be a symbolic link."
    mkdir -p "$dir"
    chmod 700 "$dir"
    roles=
    if [[ ! -f $dir/temet_work || ! -f $dir/temet_work_read ]]; then
        roles=$(sql <<< "SELECT rolname FROM pg_roles WHERE rolname IN ('temet_work','temet_work_read')") ||
            fail "Cannot check existing roles. Check PostgreSQL access."
    fi
    secret() {
        local file="$dir/$1" value
        [[ ! -L $file ]] || return 1
        if [[ ! -e $file ]]; then
            [[ $'\n'"$roles"$'\n' != *$'\n'"$1"$'\n'* ]] || return 1
            value=$(openssl rand -hex 24) || return 1
            (set -C; printf '%s\n' "$value" > "$file") || return 1
        fi
        [[ -f $file ]] || return 1
        chmod 600 "$file" || return 1
        value=$(cat "$file") || return 1
        [[ $value =~ ^[0-9a-f]{48}$ ]] || return 1
        printf '%s' "$value"
    }
    writer=$(secret temet_work) || fail "Restore the temet_work password file or check OpenSSL and file permissions."
    reader=$(secret temet_work_read) || fail "Restore the temet_work_read password file or check OpenSSL and file permissions."
fi

# Send credentials over stdin. Finish a partial setup without rotating either role.
sql <<SQL || fail "PostgreSQL bootstrap failed. Check the roles, database ownership and extensions."
SELECT 'CREATE ROLE temet_work LOGIN PASSWORD ''$writer'''
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'temet_work') \gexec
SELECT 'CREATE ROLE temet_work_read LOGIN PASSWORD ''$reader'''
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'temet_work_read') \gexec
SELECT format('ALTER ROLE %I SET %I = %L', rolname, setting, value)
FROM (VALUES ('temet_work', 'transaction_timeout', '15s'),
             ('temet_work_read', 'transaction_timeout', '15s'),
             ('temet_work_read', 'default_transaction_read_only', 'on'),
             ('temet_work_read', 'statement_timeout', '15s')) AS wanted(role_name, setting, value)
JOIN pg_roles ON rolname = role_name
WHERE NOT coalesce(setting || '=' || value = ANY(rolconfig), false) \gexec
SELECT 'CREATE DATABASE temet_work OWNER temet_work'
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'temet_work') \gexec
SELECT 'ALTER DATABASE temet_work OWNER TO temet_work'
FROM pg_database WHERE datname = 'temet_work' AND datdba <> 'temet_work'::regrole \gexec
\connect temet_work
CREATE EXTENSION IF NOT EXISTS pg_stat_statements;
CREATE EXTENSION IF NOT EXISTS pg_trgm;
SQL
