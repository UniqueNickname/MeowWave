#!/data/data/com.termux/files/usr/bin/bash
umask 077
termux-wake-lock
cd "$HOME/mw" || exit 1
sshd -p 8022 -o PasswordAuthentication=no -o KbdInteractiveAuthentication=no -o AuthenticationMethods=publickey
bash current/manage.sh boot >>logs/boot.log 2>&1
nohup bash current/watch.sh </dev/null >/dev/null 2>&1 &
