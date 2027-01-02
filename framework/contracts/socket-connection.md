# Socket connection contract

How a daemon and its callers behave on the binary socket, above the bytes that
[socket-frames.md](socket-frames.md) is about. Three programs keep it:

| Who | Where | Its decisions, one by one |
|---|---|---|
| The listener of the daemons | `shelllist_daemon_tokio::frames` | the documentation of that module |
| The client of the shell | `client::FrameClient` in `ui/client` | `framed.rs` there |
| The caller for command lines | `shelllist_daemon_core::BlockingCaller` | `blocking_caller.rs` |

## Promises

Of the listener. The tests are in `src/frames/` of `shelllist-daemon-tokio`.

| Id | Promise | Held today by |
|---|---|---|
| `socket.listener.same_user` | Nothing is read from a caller of another user, and nothing is sent to it. | `another_user_is_turned_away_before_anything_is_said` |
| `socket.listener.room` | A caller is turned away for the number of connections only while 512 are open. The journal has a warning once each time their number rises to 64. | `five_hundred_and_twelve_callers_come_in_and_no_more`, `the_journal_is_told_once_each_time_there_are_many_connections`, `only_a_rise_to_the_number_is_told` |
| `socket.listener.opening` | A caller that has not sent a right opening within the time for it is closed, and no method is called for it. | `a_caller_that_speaks_lines_of_json_is_cut_off_at_the_deadline`, `each_mismatch_closes_the_connection_and_the_journal_says_which_it_was` |
| `socket.listener.number_once` | On one connection no number is used for two requests: one that is not above all earlier ones closes the connection. | `numbers_only_go_up`, `a_number_that_is_not_above_the_earlier_ones_closes_the_connection` |
| `socket.listener.one_last_frame` | Every number that a caller used has exactly one last frame as long as the connection holds, and no frame of it comes after that, whatever crosses. | `a_number_has_one_last_frame_whoever_comes_first`, `whatever_crosses_every_number_has_one_last_frame` |
| `socket.listener.not_done` | After `NotDone` from the listener the method was not called. | `a_body_over_its_limit_is_refused_and_the_next_frame_is_read`, `what_nobody_serves_is_said_and_the_connection_goes_on`, `too_many_calls_of_one_caller_are_turned_away` |
| `socket.listener.state_first` | The first event of a watch is the whole state, and so is the first event after every `Missed`. | `a_watch_begins_with_the_whole_state_and_ends_once`, `a_watcher_that_does_not_read_misses_events_and_gets_the_whole_state` |
| `socket.listener.missed` | An event that a watcher does not get is counted in a `Missed` that it gets, unless its watch ends before. | `a_watcher_that_does_not_read_misses_events_and_gets_the_whole_state`, `a_reader_that_is_too_slow_misses_what_waits_and_nothing_else` |
| `socket.listener.same_bytes` | All watchers of an event get the same body, which is encoded and kept once. | `two_watchers_get_the_same_bytes_and_they_are_written_once`, `unsent_events_share_their_body` |
| `socket.listener.bounded` | What is kept for one connection has a limit that the caller cannot raise, whether it reads or not. | `one_caller_has_only_its_share`, `no_more_is_read_than_there_may_be_answers_that_wait`, `a_caller_that_asks_and_never_reads_is_held_back_and_cut_off`, `a_call_counts_until_its_answer_is_written`, `there_are_so_many_watches_on_a_connection`, `there_are_so_many_connections_and_one_that_ends_makes_room` |
| `socket.listener.bounded_in_all` | So has what is kept for all connections together: the number of watches, and the bytes of requests, of answers, and of states and events that are not written. It is free at once when its caller has gone, except a request whose work goes on. While others use all there is for states and events, a caller that reads hears of a change as `Missed`, and gets the whole state once there is room for it. That is after 30 seconds at the latest, when whoever does not read is cut off, unless others are quicker to use what is free then. | `all_callers_together_have_so_many_watches`, `what_waits_for_all_callers_together_is_bounded_and_first_states_count`, `a_caller_that_has_left_has_nothing_any_more`, `the_watches_of_a_caller_that_has_left_are_free_while_its_work_goes_on`, `what_waits_for_a_caller_that_has_left_is_free_while_its_work_goes_on`, `a_caller_that_reads_gets_the_state_when_who_has_the_room_is_cut_off`, `a_first_state_waits_for_room_and_is_refused_when_none_comes`, `long_requests_have_a_share_until_their_work_has_ended_and_small_ones_always_room`, `answers_that_nobody_reads_have_a_share_and_one_over_it_is_lost`, `an_end_always_comes_and_keeps_the_place_of_its_watch_until_it_is_written` |
| `socket.listener.caught_up` | A caller that lets the daemon wait for longer than there is nothing for it, by the time for this, is cut off, also when it takes each frame in time. | `a_reader_that_never_catches_up_is_cut_off_and_a_quick_one_is_not`, `a_caller_that_catches_up_again_and_again_is_not_cut_off` |
| `socket.listener.whole_request` | A caller that has begun to send a request, and has not sent the whole of it within the time for this, is cut off. One that sends nothing is not. | `a_request_that_comes_drop_by_drop_closes_the_connection_and_makes_room` |
| `socket.listener.declared` | A daemon whose tables declare a state, a request or an answer that is larger than half of what there is for it does not start, and says so. | `what_a_daemon_declares_is_at_most_half_of_what_there_is_for_it`, `work_is_held_to_its_end_and_a_daemon_that_ends_lets_nobody_in` |
| `socket.listener.goes_on` | The stream that a method declares with `then:` follows every result of it, and no refusal. | `a_result_is_followed_by_the_stream_and_its_end_is_the_last_frame`, `after_a_refusal_nothing_follows`, `another_stream_than_the_declared_one_does_not_follow` |
| `socket.listener.goes_away` | A daemon that goes away ends every watch with `Closing`, begins no call, and is gone within the time for it. | `a_daemon_that_goes_away_ends_watches_answers_calls_and_begins_nothing`, `a_daemon_that_goes_away_does_not_wait_for_ever` |
| `socket.listener.no_secrets` | Nothing of a body is in a line of its journal. | `nothing_of_a_secret_parameter_is_in_the_journal_or_in_an_error` |

Of the client of the shell. The tests are in `ui/client/tests/frames.rs` and
`ui/client/src/machine/tests.rs`.

| Id | Promise | Held today by |
|---|---|---|
| `socket.client.ends_once` | A request ends once, by its deadline at the latest, and never reaches the daemon twice. When its error says that nothing happened, the method was not called. | `nobody_waits_for_ever_and_nobody_gets_what_is_not_theirs`, `refusals_are_types_and_say_whether_anything_happened` |
| `socket.client.same_build` | It asks nothing of a daemon with another opening, says so with a value of its own, and does not connect to the same socket again. | `each_mismatch_is_told_as_a_type_and_nothing_is_asked`, `another_build_is_not_tried_again_until_it_is_another_daemon` |
| `socket.client.nothing_kept` | The daemon keeps no watch and no request for it that nobody in the shell wants any more. | `nobody_waits_for_ever_and_nobody_gets_what_is_not_theirs`, `a_request_that_nobody_waits_for_is_stopped`, `a_watch_begins_with_the_whole_state_on_every_connection` |
| `socket.client.state_first` | After each `Began` and each `Missed` the next event is a whole state that is newer than all that came before. | `a_watch_begins_with_the_whole_state_on_every_connection`, `a_reader_that_is_too_slow_is_told_once_and_begins_anew_when_it_reads`, `a_state_that_comes_by_itself_follows_what_was_missed` |
| `socket.client.no_secrets` | Nothing of a body is in its log or in an error, except what a refusal of a method itself says. | `nothing_of_a_secret_is_in_the_log_or_in_an_error` |

These are tests of examples and of random play. None of it is proved.

## The most that a daemon keeps

With the limits that every daemon has (`FrameLimits::default`) and 512 connections, whatever
their callers send and however little they read. In bytes, and the same in MiB:

| What | How many, and how large | Bytes | MiB |
|---|---|---:|---:|
| Room to read into | 512 connections, 32 KiB each | 16,777,216 | 16 |
| Requests over 64 KiB, from their header until their work has ended | a limit for all | 201,326,592 | 192 |
| Requests of 64 KiB or less | 512 that are being read and 64 calls | 37,748,736 | 36 |
| Which part of a stream is watched | 1,024 watches, 64 KiB each | 67,108,864 | 64 |
| States and events that are not written, each with 256 bytes more | a limit for all | 268,435,456 | 256 |
| Answers over 64 KiB that are not written | a limit for all | 201,326,592 | 192 |
| Answers of 64 KiB or less that are not written | 64 calls | 4,194,304 | 4 |
| Ends that the daemon gave and that are not written | 1,024 watches, 64 KiB each | 67,108,864 | 64 |
| Frames of a few bytes that are not written: refusals, `Stopped`, `Missed` | 320 on a connection, 256 bytes each | 41,943,040 | 40 |
| **Together** | | **905,969,664** | **864** |

It is a sum of limits, not what a daemon uses. In real use there are a few connections, and
nearly nothing waits.

One caller may have 128 MiB of the 256 MiB of states and events (`FrameLimits::unsent_bytes`),
where it was 64 MiB before, so that a daemon can declare a state of 64 MiB. That is a part of the
row and not a row of its own, so the sum is the same. What changed is that two callers who do not
read can use up what there is for all, where it took four, until they are cut off. And a declared
state can be twice as large, which counts in the first point below.

What is not in it:

- **What the daemon itself has of a body**: a value that it has read from a request, a state or
  an answer while it is being encoded. A state for which there is no room is dropped at once, so
  there is one of these for each thread that encodes one. An answer is counted when its work has
  ended.
- **The listener itself**: its tasks and tables were 1.2 MiB for 1,024 quiet watches when it was
  measured.
- **The rest of the last step.** A body that grows while it is encoded can have room for twice its
  bytes. Nothing is written into that room, and it is not counted.
- **What the allocator keeps.** When callers leave, the daemon frees what waited for them, and the
  allocator keeps a part of that for the next ones and does not give it back to the system. So the
  process looks large afterwards, and does not grow with each crowd. Measured with 30 crowds, one
  after the other, of 1,024 watches each and up to 256 MiB that nobody read: after a crowd had
  left, less than 1 MiB was in use and 85 to 200 MiB were still of the process. With a crowd it had
  260 MiB at the first, and never more than 287 MiB later. Told to give back what is free, the
  allocator kept 8 MiB.

The largest single message is a request of `daemons/clip`: content of 64 MiB for the clipboard. It
counts with the requests and not with the 128 MiB of one caller's states and events. Two of them
fit at once. A third is refused with `NotDone::Busy` before it is read into memory, and nothing has
happened then.

A daemon that has other limits has another sum. An answer over its limit is lost
(`Unknown::Unwritable`), a request over it is refused (`NotDone::Busy`), and a state waits.

**A program that is started for one connection** (`serve_connection`) has the same limits, and its
"all callers" are this one. There is no sum over several such programs, and none of them knows of
the others: the table holds for each process, with one connection in it. That is 453,165,056 bytes
(432 MiB) for any daemon, and about 104 MiB for one without streams and with small requests,
nearly all of it answers. How many processes there are is for the unit that starts them. The three
sockets of root in `daemons/update` have `MaxConnections=`: 4 for actions, 4 for the choices of
packages and 8 for what was observed, so 16 at most, each for 3 or 4 seconds (`RuntimeMaxSec=`). The
last one is open to every account and has answers of up to 96 MiB, so its programs have
`MemoryMax=256M` too: that also holds what is not in the table, and a program that needs more ends
with the connection of its own caller and of nobody else.

## What is not promised

- **`Ended::Stopped` and a dropped request do not say that nothing happened.** Only a read is
  dropped with its caller.
- **The text of a panic** is printed by the standard library, whatever is in it. The listener
  does not repeat it. A method that handles a secret must not put it into a panic.
- **An end cannot be told** when the connection breaks. The caller finds out by itself.
