#!/data/data/com.termux/files/usr/bin/bash
set -euo pipefail
umask 077
cd "$HOME/mw"
ip=$1
[[ $ip =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]]
mkdir -p tls data/storage logs run backups "$HOME/.termux/boot"
if [[ ! -e tls/phone.key ]]; then
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
        -keyout tls/phone.key -out tls/phone.crt -days 365 -subj "/CN=$ip" \
        -addext "subjectAltName=IP:$ip" -addext 'basicConstraints=critical,CA:FALSE' \
        -addext "extendedKeyUsage=serverAuth"
fi
openssl x509 -in tls/phone.crt -checkip "$ip" -noout | grep -q 'does match'
echo "$ip" > host
cat > nginx.conf <<EOF
worker_processes 1;
pid $HOME/mw/run/nginx.pid;
error_log $HOME/mw/logs/nginx.log crit;
events { worker_connections 512; }
http {
    access_log off;
    server_tokens off;
    ssl_certificate $HOME/mw/tls/phone.crt;
    ssl_certificate_key $HOME/mw/tls/phone.key;
    ssl_protocols TLSv1.2 TLSv1.3;
    client_max_body_size 0;
    proxy_request_buffering off;
    proxy_buffering off;
    proxy_http_version 1.1;
    proxy_set_header Connection "";
    proxy_set_header X-Forwarded-For "";
    proxy_set_header Forwarded "";
    allow 10.0.0.0/8;
    allow 172.16.0.0/12;
    allow 192.168.0.0/16;
    allow 127.0.0.1;
    deny all;
    server {
        listen 8443 ssl;
        location / { proxy_pass http://127.0.0.1:8787; }
    }
    server {
        listen 8444 ssl;
        location / { proxy_pass http://127.0.0.1:8788; }
    }
}
EOF
nginx -t -p "$HOME/mw/" -c "$HOME/mw/nginx.conf"
install -m 700 "$2/boot.sh" "$HOME/.termux/boot/10-meowwave"
if [[ ! -e ~/.bash_profile && ! -e ~/.profile && ! -e ~/.bash_login ]]; then
    echo 'if [[ $- == *i* && -z $SSH_CONNECTION ]]; then bash ~/.termux/boot/10-meowwave; fi' > ~/.bash_profile
fi
termux-wake-lock
