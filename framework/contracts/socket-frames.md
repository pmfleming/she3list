# Socket frames contract

The bytes between a daemon and its callers: the opening block and the header of a frame, in
`framework/crates/shelllist-daemon-core/src/socket`. The documentation of that module says
what they are for, and what is left to the programs that use them.

## Promises

The first two of each kind are those of the lens's example
`lenses/tv/examples/frame-codec`: reading gives back what was written, and nothing else is
accepted.

| Id | Promise | Held today by, in `tests/socket/` |
|---|---|---|
| `socket.opening.round_trip` | For every opening, `decode` returns from what `encode` wrote the same opening. | `opening.rs`: `an_opening_is_read_as_it_was_written` |
| `socket.opening.canonical` | For every 72 bytes, `decode` never panics, and what it accepts is exactly what `encode` writes. | `opening.rs`: `no_other_opening_is_accepted` |
| `socket.opening.same_build` | `check` lets a connection go on only if the other side sent the same name and the same fingerprint. | `opening.rs`: `only_the_same_opening_goes_on`, `each_difference_has_its_case` |
| `socket.header.round_trip` | For every header and length that `encode` accepts, `decode` returns both unchanged; `encode` refuses exactly a `Stop` with a body. | `frames.rs`: `a_header_is_read_as_it_was_written` |
| `socket.header.canonical` | For every 15 bytes, `decode` never panics, and what it accepts is exactly what `encode` writes. | `frames.rs`: `no_other_header_is_accepted` |
| `socket.header.one_direction` | No 15 bytes are a header from a caller and a header from a daemon. | `frames.rs`: `no_other_header_is_accepted` |

As statements, for both directions `H` of a header:

```text
∀ o,    Opening::decode(o.encode()) = Ok(o)
∀ b,    Opening::decode(b) = Ok(o) → o.encode() = b
∀ a b,  a.check(b) = Ok(()) ↔ b = a.encode()
∀ h n,  match h.encode(n) { Some(b) => H::decode(b) = Ok((h, n)), None => h is Stop ∧ n > 0 }
∀ b,    H::decode(b) = Ok((h, n)) → h.encode(n) = Some(b)
∀ b,    ¬ (FromCaller::decode(b) is Ok ∧ FromDaemon::decode(b) is Ok)
```

These tests take random values, so they support the promises and do not prove them.

## What is not promised

- **A body has no canonical form.** The encoder reads a number that was written with needless
  bytes. So the second promise holds for the header and the opening, not for what follows.
- **The limits are not in the header.** A header may claim up to 4 GiB. The reader asks for the
  limit before it keeps any of the body.
