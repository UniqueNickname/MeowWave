#!/data/data/com.termux/files/usr/bin/bash
set -Eeuo pipefail
umask 077
cd "$HOME/mw"
export MEOWWAVE_DB_PATH="$HOME/mw/data/server.sqlite"
export MEOWWAVE_BIND=127.0.0.1:8787
export MEOWWAVE_TERMUX_CA_BUNDLE="$PREFIX/etc/tls/cert.pem"
test -s "$MEOWWAVE_TERMUX_CA_BUNDLE"
root="$HOME/mw/data/storage"
mkdir -p run logs backups data/storage
exec 9>run/deploy.lock
flock -n 9 || { echo "Deployment in progress" >&2; exit 1; }
action=$1
old=$(readlink current || true)

alive() {
    local pid
    [[ -s run/$1.pid ]] || return 1
    pid=$(cat "run/$1.pid")
    [[ $pid =~ ^[0-9]+$ && $(readlink "/proc/$pid/exe") == "$HOME/mw/releases/"*/"$1" ]]
}

stop() {
    if alive "$1"; then
        kill -TERM "$(cat "run/$1.pid")"
        for i in {1..100}; do
            if ! alive "$1"; then return 0; fi
            sleep .1
        done
        echo "Stop timeout: $1" >&2
        return 1
    fi
}

spawn() {
    local name=$1
    shift
    if alive "$name"; then return; fi
    nohup "$PWD/current/$name" "$@" 9>&- </dev/null >>"logs/$name.log" 2>&1 &
    echo $! >"run/$name.pid"
}

ready() {
    alive "$1" || return 1
    if [[ $1 == server ]]; then
        curl -fsS --max-time 3 http://127.0.0.1:8787/health/ready 2>/dev/null | grep -q '"ok"'
    else
        [[ $(curl -s --max-time 3 -o /dev/null -w '%{http_code}' http://127.0.0.1:8788/) == 404 ]]
    fi
}

wait_ready() {
    for i in {1..90}; do
        if ready "$1"; then return 0; fi
        alive "$1" || break
        sleep 1
    done
    echo "$1 failed health check" >&2
    tail -n 5 "logs/$1.log" >&2
    return 1
}

heartbeat() {
    sqlite3 -readonly -cmd '.timeout 3000' data/server.sqlite "select count(*) from storage_nodes where enabled=1 and revoked_at is null
         and last_heartbeat >= 1000 * (unixepoch() - 60);" | grep -Eq '^[1-9][0-9]*$'
}

start() {
    if [[ -f data/runtime.env ]]; then source data/runtime.env; fi
    spawn server
    wait_ready server
    if [[ -s $root/node-credential.json ]]; then
        spawn storage serve "$root" 80000000000 5000000000 127.0.0.1:8788
        wait_ready storage
        for i in {1..35}; do
            if heartbeat && ready storage; then return 0; fi
            sleep 1
        done
        echo 'Missing Storage heartbeat' >&2
        return 1
    elif [[ $action == init || $action == boot || $action == restart ]]; then
        current/storage check "$root" 80000000000 5000000000
        echo 'Storage pairing required'
    else
        echo 'Missing Storage credentials' >&2
        return 1
    fi
}

gateway() {
    if [[ ! -s run/nginx.pid ]] || ! kill -0 "$(cat run/nginx.pid)" 2>/dev/null; then
        nginx -p "$HOME/mw/" -c "$HOME/mw/nginx.conf" 9>&-
    fi
    local host
    host=$(cat host)
    curl --noproxy '*' -fsS --max-time 5 --cacert tls/phone.crt \
        --resolve "$host:8443:127.0.0.1" "https://$host:8443/health/ready"
    if [[ -s $root/node-credential.json ]]; then
        [[ $(curl --noproxy '*' -sS --max-time 5 --cacert tls/phone.crt \
            --resolve "$host:8444:127.0.0.1" -o /dev/null -w '%{http_code}' "https://$host:8444/") == 404 ]]
    fi
}

backup() {
    local db
    mkdir "$snap"
    for db in data/server.sqlite data/storage/storage.sqlite; do
        if [[ -s $db ]]; then
            local dest="$snap/$(basename "$db")"
            sqlite3 "$db" ".timeout 10000" ".backup '$dest'"
            [[ $(sqlite3 "$dest" 'pragma quick_check') == ok ]]
        fi
    done
    for key in data/server.sqlite.offline-key data/storage/node-credential.json; do
        if [[ -s $key ]]; then cp -p "$key" "$snap/"; fi
    done
    echo "Backup: $snap"
}

schema() {
    for db in data/server.sqlite data/storage/storage.sqlite; do
        if [[ -s $db ]]; then
            sqlite3 "$db" 'SELECT type,name,sql FROM sqlite_schema ORDER BY type,name;'
        fi
    done | sha256sum
    sqlite3 data/server.sqlite "select version,hex(checksum),success from _sqlx_migrations order by version" | sha256sum
}

switch_to() {
    ln -s "$1" "run/link.$$"
    mv -Tf "run/link.$$" "$2"
}

recover() {
    trap - ERR
    echo "Deployment failed; recovering $old" >&2
    stop storage
    stop server
    if [[ $action == import ]]; then
        if [[ -d $snap/original ]]; then
            if [[ -d data ]]; then mv data "$snap/failed-import"; fi
            mv "$snap/original" data
        fi
        start
        gateway
    elif [[ -n $old && -d $old ]]; then
        for db in data/server.sqlite data/storage/storage.sqlite; do
            if [[ -s $snap/$(basename "$db") ]]; then
                sqlite3 "$db" ".restore '$snap/$(basename "$db")'"
            fi
        done
        switch_to "$old" current
        # A faulty new health probe must not block recovery of the known-good pair.
        flock -u 9
        bash current/manage.sh boot
    fi
    exit 1
}

snap="backups/$(date -u +%Y%m%d-%H%M%S)-$$"
case "$action" in
    status)
        echo "Current: $old Previous: $(readlink previous || true)"
        for name in server storage; do
            echo "$name $(cat current/$name.version) $(sha256sum current/$name | cut -c1-16)"
            if ready "$name"; then echo ready; else echo DOWN; fi
        done
        echo "https://$(cat host):8443 https://$(cat host):8444"
        sqlite3 "$MEOWWAVE_DB_PATH" "select 'heartbeat age (s)',unixepoch()-last_heartbeat/1000 from storage_nodes where enabled=1;"
        df -h data
        ready server && ready storage && heartbeat || exit 1
        gateway
        exit ;;
    logs) tail -n 60 logs/*.log; exit ;;
    backup) backup; exit ;;
    import)
        [[ -s incoming/server.sqlite && -s incoming/storage/node-credential.json ]]
        (cd incoming && sha256sum -c SHA256SUMS)
        [[ $(sqlite3 incoming/server.sqlite 'pragma quick_check') == ok ]]
        [[ $(sqlite3 incoming/storage/storage.sqlite 'pragma quick_check') == ok ]]
        next=$old ;;
    boot|restart)
        if [[ $action == restart ]]; then stop storage; stop server; fi
        start
        gateway
        exit ;;
    rollback)
        next=$(readlink previous)
        [[ -d $next && -s $next/schema ]] || exit 1
        if [[ $(schema) != "$(cat "$next/schema")" ]]; then
            echo "Schema differs. Restore matching backup offline, keeping newer data."
            exit 1
        fi ;;
    init|update)
        next="releases/$2"
        if [[ $action == init ]]; then bash "$next/setup.sh" "$3" "$next"; fi
        for name in server storage; do
            if [[ ! -s $next/$name ]]; then
                cp -p "$old/$name" "$old/$name.version" "$next/"
            fi
        done ;;
    *) exit 2 ;;
esac
if [[ -s run/nginx.pid ]] && kill -0 "$(cat run/nginx.pid)" 2>/dev/null; then
    nginx -p "$HOME/mw/" -c "$HOME/mw/nginx.conf" -s quit
    for i in {1..100}; do [[ -s run/nginx.pid ]] || break; sleep .1; done
    [[ ! -s run/nginx.pid ]]
fi
stop storage
stop server
trap 'trap - ERR; start; gateway; exit 1' ERR
backup
trap recover ERR
if [[ $action == import ]]; then
    mv data "$snap/original"
    mv incoming data
else
    switch_to "$next" current
fi
start
schema >"$next/schema"
gateway
install -m 700 current/boot.sh "$HOME/.termux/boot/10-meowwave"
if [[ -f current/watch.sh ]]; then
    nohup bash current/watch.sh 9>&- </dev/null >/dev/null 2>&1 &
fi
if [[ -n $old && $old != "$next" ]]; then switch_to "$old" previous; fi
trap - ERR
echo "Activated $next"
