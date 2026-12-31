# Test fixtures

`localhost.key` is a private key, and it is public on purpose. With `localhost.pem`, its
self-signed certificate for `localhost` and `127.0.0.1` (valid until September 2126), it
serves the HTTPS server that `tests/cases/http.rs` starts on the loopback interface.
Nothing else trusts or uses the pair, so it protects nothing and need not be replaced.

`python-v1.json` holds hashes made by the earlier Python program, which the manifest
code must still produce.
