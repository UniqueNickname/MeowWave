"""Bundle the public phone certificate only for this address and debug APK."""
import os
import subprocess as sp
from pathlib import Path
import ipaddress

from bootstrap import CONFIG


def resources(directory: Path, host: str, certificate: bytes):
    address = ipaddress.IPv4Address(host)
    if not address.is_private or address.is_loopback or address.is_unspecified:
        raise ValueError("Expected LAN address")
    (directory / "res/raw").mkdir(exist_ok=True, parents=True)
    (directory / "res/xml").mkdir(exist_ok=True, parents=True)
    (directory / "res/raw/phone.crt").write_bytes(certificate)
    (directory / "AndroidManifest.xml").write_text(
        '<manifest xmlns:android="http://schemas.android.com/apk/res/android">'
        '<application android:networkSecurityConfig="@xml/phone_network" /></manifest>',
        encoding="utf-8")
    (directory / "res/xml/phone_network.xml").write_text(
        '<network-security-config><domain-config cleartextTrafficPermitted="false">'
        f'<domain includeSubdomains="false">{address}</domain>'
        '<trust-anchors><certificates src="@raw/phone"/></trust-anchors>'
        '</domain-config></network-security-config>', encoding="utf-8")


def build_apk(host, root):
    directory = CONFIG / "android"
    resources(directory, host, (CONFIG / "phone.crt").read_bytes())
    env = dict(os.environ, MEOWWAVE_PHONE_DEBUG_RESOURCES=str(directory))
    sp.run(["npm.cmd", "run", "tauri", "--", "android", "build", "--ci", "--debug",
            "--apk", "--target", "aarch64", "--split-per-abi"],
           cwd=root / "apps/client", env=env, check=True)
