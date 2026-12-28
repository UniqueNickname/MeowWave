#!/data/data/com.termux/files/usr/bin/bash
# Run in Termux alongside lan.py, on the paired M51 deployment only.
set -euo pipefail
umask 077
cd "$HOME/meowwave"
launcher="$HOME/.termux/boot/meowwave-lan"
conf=config/nginx.conf
command -v flock >/dev/null
test -f tls/m51.crt
test -d "$HOME/.termux/boot"
test ! -e "$launcher"
test ! -e config/nginx.pre-lan
test ! -e config/lan-allow.conf
test ! -e lan.py
test "$(grep -Ec '^[[:space:]]*allow ' "$conf")" = 1
grep -Eq '^[[:space:]]*allow 192\.168\.1\.0/24;' "$conf"
grep -Eq '^[[:space:]]*deny all;' "$conf"
cp -p "$conf" config/nginx.pre-lan
cp "$(dirname "$0")/lan.py" lan.py
printf ' allow 192.168.1.0/24;\n' > config/lan-allow.conf
sed 's|^ *allow 192\.168\.1\.0/24;| include lan-allow.conf;|' "$conf" > config/nginx.lan
nginx -p "$PWD/" -t -c config/nginx.lan
mv config/nginx.lan "$conf"
cat > "$launcher" <<'BOOT'
#!/data/data/com.termux/files/usr/bin/bash
cd "$HOME/meowwave" || exit 1
nohup flock -n run/lan.lock bash -c 'while true; do python3 lan.py; sleep 5; done' \
    </dev/null >>logs/lan.log 2>&1 &
BOOT
chmod 700 "$launcher"
"$launcher"
