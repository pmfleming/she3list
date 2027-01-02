"""VM-only generic activation/SecretAgent regression (synthetic PSK)."""
import queue
import subprocess
import threading
import time


def run(*args):
    return subprocess.run(args, check=True, capture_output=True, text=True, timeout=40).stdout


class Refused(Exception):
    pass


class Client:
    """One connection to the daemon that is asked for secrets, by way of nm-test-caller."""

    def __init__(self):
        self.process = subprocess.Popen(["nm-test-caller"], stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, text=True)
        self.answers = queue.Queue()
        self.events = queue.Queue()
        self.pending = []
        threading.Thread(target=self.read, daemon=True).start()
        self.event("watching")

    def read(self):
        for line in self.process.stdout:
            kind, _, rest = line.rstrip("\n").partition(" ")
            (self.events if kind == "event" else self.answers).put((kind, rest))
        for waiting in [self.events, self.answers]:
            waiting.put(("eof", ""))

    def call(self, *words):
        """What the daemon answers, as words. What it refuses is an exception."""
        self.process.stdin.write(" ".join(words) + "\n")
        self.process.stdin.flush()
        kind, answer = self.answers.get(timeout=60)
        if kind != "ok":
            raise Refused(answer or kind)
        return answer

    def event(self, *begin, timeout=60):
        """The next event that begins with these words, as a list of the words after them."""
        begin = list(begin)
        for index, event in enumerate(self.pending):
            if event[:len(begin)] == begin:
                return self.pending.pop(index)[len(begin):]
        deadline = time.monotonic() + timeout
        while True:
            try:
                kind, rest = self.events.get(timeout=max(0.01, deadline - time.monotonic()))
            except queue.Empty:
                raise AssertionError(f"timed out; unmatched events: {self.pending}") from None
            assert kind != "eof", "the connection ended"
            event = rest.split(" ")
            if event[:len(begin)] == begin:
                return event[len(begin):]
            self.pending.append(event)
            assert len(self.pending) < 256, "unexpected event flood"

    def close(self):
        self.process.stdin.close()
        try:
            self.process.wait(timeout=8)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


def registered(client):
    deadline = time.monotonic() + 30
    while "registered=true" not in client.call("registered").split(" "):
        assert time.monotonic() < deadline, "agent never recovered"
        time.sleep(0.2)


def prompt(client):
    # Empty NOT_SAVED credentials force a real GetSecrets call, not a keyring hit.
    run("nmcli", "connection", "modify", "compatibility-test",
        "802-11-wireless-security.psk", "", "802-11-wireless-security.psk-flags", "2")
    # A connect to the network deliberately fails early when no usable saved password
    # exists. Generic saved-profile activation explicitly delegates secrets to NM.
    identity = run("nmcli", "-g", "connection.uuid", "connection", "show", "compatibility-test").strip()
    active_path = client.call("activate", identity, "wlan0")
    request, *_ = client.event("requested")
    return active_path, request


def wait_connected(expected):
    deadline = time.monotonic() + 30
    while run("nmcli", "-g", "GENERAL.STATE", "device", "show", "wlan0").startswith("100 ") != expected:
        assert time.monotonic() < deadline, "unexpected device state"
        time.sleep(0.2)


def main():
    client = Client()
    try:
        registered(client)
        run("nmcli", "connection", "down", "compatibility-test")
        before_uuid = run("nmcli", "-g", "connection.uuid", "connection", "show", "compatibility-test")
        _, stale_secret = prompt(client)
        run("systemctl", "stop", "NetworkManager")
        client.event("cancelled", stale_secret)
        time.sleep(1)
        assert subprocess.run(["systemctl", "is-active", "--quiet", "NetworkManager"]).returncode != 0
        run("systemctl", "start", "NetworkManager")
        registered(client)
        assert run("nmcli", "-g", "connection.uuid", "connection", "show", "compatibility-test") == before_uuid
        run("nmcli", "device", "wifi", "list", "--rescan", "yes", "ifname", "wlan0")
        _, fresh_secret = prompt(client)
        assert fresh_secret != stale_secret
        assert client.call("provide", fresh_secret, "once", "ABCD1234") == "accepted=true"
        wait_connected(True)
        # Explicitly deactivate another pending generic activation; NM must
        # cancel its outstanding SecretAgent request rather than leave a prompt.
        run("nmcli", "connection", "down", "compatibility-test")
        active_path, secret = prompt(client)
        client.call("deactivate", active_path)
        client.event("cancelled", secret)
        wait_connected(False)
        assert run("nmcli", "-g", "connection.uuid", "connection", "show", "compatibility-test") == before_uuid
    finally:
        client.close()


if __name__ == "__main__":
    main()
