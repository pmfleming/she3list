# Socket frames contract

The bytes between a daemon and its callers: the opening block and the header of a frame, in
`framework/crates/shelllist-daemon-core/src/socket`, and what a declared api adds to them. The documentation of that module says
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

## The declaration of an api

What `declare_api!` with `on: socket;` and the build script of an api crate promise, in
`src/api.rs` and `src/socket/fingerprint.rs`. The tests are in `tests/declared.rs`, in those two
files, in `src/made_up.rs`, and in every crate with a declaration: the macro writes them there.

| Id | Promise | Held today by |
|---|---|---|
| `socket.api.numbers` | In one table, every method has a number of its own and every stream has one, and `from_number` gives back exactly the one it belongs to, for every other number `None`. Two tables of a crate have no number in common. | `a_number_is_the_table_and_the_place`, `every_number_leads_back`, and the compiler for the tables |
| `socket.api.limits` | The limit for a header is that of its method or stream, and `None` exactly for a method or stream that the table does not have. What the daemon writes for it is never larger. | `every_header_has_its_limit`, `what_the_daemon_cannot_take_or_give_is_a_refusal` |
| `socket.api.refusals_fit` | Every answer and every end that the framework gives by itself fits into the limit of every method and stream, and is read there as what it was. | `what_the_framework_says_fits_every_method_and_stream` |
| `socket.api.as_read` | Every type of a declaration is written as exactly the bytes that are read for the same value, also where an `Option` or a list is empty and for every variant, and none contains itself. | `every_type_is_written_as_it_is_read`, `every_example_is_read_as_it_was_written` |
| `socket.api.fingerprint` | The fingerprint of an api changes with every file of the framework core and its manifest, with every file in `src` of the api crate, and with those of every crate in a folder that it uses, directly or not. | `every_file_of_this_crate_counts`, `the_crates_that_an_api_uses_are_found`, `every_change_gives_another_one` |

`socket.api.as_read` is held for the values that are made up, one for each choice in a type, and
not for every value.

## What is not promised

- **A body has no canonical form.** The encoder reads a number that was written with needless
  bytes. So the second promise holds for the header and the opening, not for what follows.
- **The limits are not in the header.** A header may claim up to 4 GiB. The reader asks for the
  limit before it keeps any of the body.
