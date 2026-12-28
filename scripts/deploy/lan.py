"""Termux Wi-Fi discovery for the paired HTTPS front end. No account data."""
import hashlib
import ipaddress
import os
from pathlib import Path
import socket
import ssl
import struct
import subprocess
import time

PORT = 38443
PREFIX = b"MeowWave/1 "
PRIVATE = tuple(map(ipaddress.ip_network, ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")))


def private_wifi(address, mask):
    subnet = ipaddress.IPv4Network((address, mask), strict=False)
    if subnet.prefixlen <= 30 and any(subnet.subnet_of(block) for block in PRIVATE):
        return subnet
    return None


def wifi(sock):
    import fcntl
    # Termux on the M51 exposes the Wi-Fi address and netmask via SIOCGIF*.
    def field(request):
        result = fcntl.ioctl(sock, request, struct.pack("256s", b"wlan0"))
        return socket.inet_ntoa(result[20:24])

    try:
        return private_wifi(field(0x8915), field(0x891b))
    except (OSError, ValueError):
        return None


def reply(network, source, data, pin):
    if (network and len(data) == len(PREFIX) + 16 and data.startswith(PREFIX)
            and ipaddress.IPv4Address(source) in network):
        return data + pin
    return None


def update_access(root, network):
    rule = root / "config/lan-allow.conf"
    content = f"allow {network};\n" if network else "# Wi-Fi unavailable\n"
    temp = rule.with_suffix(".tmp")
    temp.write_text(content)
    temp.replace(rule)
    nginx = ["nginx", "-p", str(root) + "/", "-c", "config/nginx.conf"]
    subprocess.run(nginx + ["-t"], check=True, timeout=5)
    subprocess.run(nginx + ["-s", "reload"], check=True, timeout=5)


def serve(root):
    os.umask(0o077)
    cert = (root / "tls/m51.crt").read_text()
    pin = hashlib.sha256(ssl.PEM_cert_to_DER_cert(cert)).digest()
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.bind(("0.0.0.0", PORT))
        sock.settimeout(1)
        next_check = 0
        next_response = 0
        network = None
        while True:
            now = time.monotonic()
            if now >= next_check:
                current = wifi(sock)
                if current != network or not next_check:
                    update_access(root, current)
                    network = current
                next_check = now + 1
            try:
                data, peer = sock.recvfrom(len(PREFIX) + 17)
            except socket.timeout:
                continue
            response = reply(network, peer[0], data, pin)
            if response and time.monotonic() >= next_response:
                next_response = time.monotonic() + 0.02
                try:
                    sock.sendto(response, peer)
                except OSError:
                    # The interface can disappear between receive and send.
                    next_check = 0


if __name__ == "__main__":
    serve(Path.home() / "meowwave")
