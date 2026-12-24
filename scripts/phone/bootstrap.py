"""USB setup for a fresh F-Droid Termux. Only the public key is typed."""
import base64
import ipaddress
import os
from pathlib import Path
import re
import subprocess as sp
import time

CONFIG = Path(os.environ.get("LOCALAPPDATA", Path.home())) / "MeowWave" / "deploy"
SDK = Path(os.environ.get("ANDROID_HOME", CONFIG.parents[1] / "Android" / "Sdk"))
ADB = str(SDK / "platform-tools" / "adb.exe")
KEY = CONFIG / "phone"
HOSTS = CONFIG / "known_hosts"


def adb(*args):
    return sp.check_output([ADB, "-d", *args], text=True).strip()


def bootstrap():
    CONFIG.mkdir(exist_ok=True, parents=True)
    if not KEY.exists():
        sp.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", KEY,
                "-C", "meowwave-deploy"], check=True)
    pub = KEY.with_suffix(".pub").read_text().split()
    if pub[0] != "ssh-ed25519" or not re.fullmatch(r"[a-zA-Z0-9+/=]+", pub[1]):
        raise ValueError("Invalid public key")
    addr = re.search(r"inet ([0-9.]+)/", adb("shell", "ip -4 addr show wlan0"))
    if not addr or not ipaddress.IPv4Address(addr[1]).is_private:
        raise RuntimeError("Connect phone to private Wi-Fi")
    host = addr[1]
    user = re.search(r"uid:(\d+)", adb("shell", "pm list packages -U com.termux | grep 'com.termux '"))
    if not user:
        raise RuntimeError("Install and open Termux first")
    login = f"u0_a{int(user[1])-10000}@{host}"
    # A fresh install has no remote shell. Never send a password over ADB.
    command = f"""set -e
umask 077
mkdir -p ~/.ssh
key='{pub[0]} {pub[1]}'
grep -qF "$key" ~/.ssh/authorized_keys 2>/dev/null || echo "$key" >> ~/.ssh/authorized_keys
chmod 600 ~/.ssh/authorized_keys
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y -o Dpkg::Options::=--force-confold openssl openssl-tool openssh
ssh-keygen -A
sshd -p 8022 -o PasswordAuthentication=no -o KbdInteractiveAuthentication=no -o AuthenticationMethods=publickey
"""
    if "com.termux/com.termux.app.TermuxActivity" not in adb("shell", "dumpsys window | grep mCurrentFocus"):
        raise RuntimeError("Unlock phone and open a fresh Termux prompt")
    text = "echo " + base64.b64encode(command.encode()).decode() + " | base64 -d | bash"
    adb("shell", "input text '" + text.replace(" ", "%s") + "'")
    adb("shell", "input keyevent ENTER")
    port = adb("forward", "tcp:0", "tcp:8022")
    try:
        for _ in range(120):
            result = sp.run(["ssh", "-p", port, "-i", KEY, "-o", "BatchMode=yes",
                             "-o", "ConnectTimeout=3", "-o", "StrictHostKeyChecking=accept-new",
                             "-o", "HostKeyAlgorithms=ssh-ed25519",
                             "-o", f"HostKeyAlias=[{host}]:8022",
                             "-o", f'UserKnownHostsFile="{HOSTS.as_posix()}"',
                             login.split("@")[0] + "@127.0.0.1", "id -un"],
                            capture_output=True, text=True)
            if result.returncode == 0 and result.stdout.strip() == login.split("@")[0]:
                break
            time.sleep(3)
        else:
            raise RuntimeError("Check apt and sshd in Termux")
        (CONFIG / "target").write_text(login, encoding="ascii")
    finally:
        adb("forward", "--remove", "tcp:" + port)
    for package in ("com.termux", "com.termux.boot"):
        adb("shell", "dumpsys deviceidle whitelist +" + package)
    return login
