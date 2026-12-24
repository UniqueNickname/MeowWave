"""Initialize a new, empty instance using supported CLI and authenticated API."""
import getpass
import json
import re
import secrets
import ssl
import subprocess as sp
import urllib.request
import uuid

from bootstrap import CONFIG


def provision(ssh, host, user="owner", password=None):
    if not re.fullmatch(r"[a-zA-Z0-9_]{3,32}", user):
        raise ValueError("Invalid owner name")
    base = "cd ~/mw; export MEOWWAVE_DB_PATH=$PWD/data/server.sqlite; "

    def read(cmd):
        return ssh(base + cmd, stdout=sp.PIPE).stdout.decode().strip()

    if read("test -s data/storage/node-credential.json && echo paired || echo new") == "paired":
        return
    empty = read("sqlite3 data/server.sqlite 'select count(*) from users'") == "0"
    if password is None:
        password = getpass.getpass(f"Password for {user} (12-128 chars): ")
        if empty and password != getpass.getpass("Repeat: "):
            raise ValueError("Passwords differ")
    if not 12 <= len(password) <= 128 or not password.isprintable():
        raise ValueError("Invalid password")

    def prompt(cmd, values):
        # Local pseudo-terminal for rpassword. No credentials in argv, logs or files.
        ssh(base + f"script -q -E never -e -c '{cmd}' /dev/null",
            input=("\n".join(values) + "\n").encode(), stdout=sp.DEVNULL)

    if empty:
        prompt("current/server bootstrap-admin " + user, [password, password])
    code = read("current/server desktop-enroll " + user).split()[-1]
    ctx = ssl.create_default_context(cafile=str(CONFIG / "phone.crt"))
    client = urllib.request.build_opener(urllib.request.ProxyHandler({}),
                                         urllib.request.HTTPSHandler(context=ctx))

    def post(path, body, token=None):
        headers = {"Content-Type": "application/json", "Idempotency-Key": str(uuid.uuid4())}
        if token:
            headers["Authorization"] = "Bearer " + token
        request = urllib.request.Request("https://" + host + ":8443/v1/" + path,
                                         json.dumps(body).encode(), headers)
        with client.open(request, timeout=30) as reply:
            return json.loads(reply.read() or b"{}")

    session = post("auth/login", dict(username=user, password=password,
                   desktop_proof=secrets.token_urlsafe(32), desktop_enrollment=code,
                   device=dict(platform="windows", id=str(uuid.uuid4()), name="MeowWave setup")))
    token = session["access_token"]
    try:
        node = read("sqlite3 data/storage/storage.sqlite 'select node_id from identity'")
        pairing = post("admin/storage/pairings",
                       dict(node_id=node, endpoint=f"https://{host}:8444"), token)
        prompt("current/storage pair $PWD/data/storage 80000000000 5000000000 "
               "http://127.0.0.1:8787", [pairing["token"]])
    finally:
        post("auth/logout", {}, token)
    ssh("cd ~/mw && bash current/manage.sh restart")
