#!/data/data/com.termux/files/usr/bin/bash
set -eu
cd "$HOME/mw"
exec 8>run/watch.lock
flock -n 8 || exit 0
echo $$ >run/watch.pid
while sleep 60; do
    for service in server storage nginx; do
        if [[ ! -s run/$service.pid ]] || ! kill -0 "$(cat "run/$service.pid")" 2>/dev/null; then
            bash current/manage.sh boot 8>&- >>logs/boot.log 2>&1 || true
            break
        fi
    done
done
