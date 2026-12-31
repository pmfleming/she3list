# Security Policy

## Reporting a vulnerability

Do not open a public issue for a suspected vulnerability. Open a private security advisory on the repository instead ("Report a vulnerability" under its Security tab). Include affected versions, reproduction steps, impact, and any suggested mitigation.

Reports will be acknowledged within seven days. A fix and disclosure timeline will be coordinated with the reporter after validation.

## Scope

Supported code is the current `main` branch, all of it: the daemons and their framework, the user interface, the store and the tools. Security-sensitive areas include request validation on the daemons' sockets and D-Bus, what the daemons keep on disk (notifications, clipboard history, credentials), external command execution, filesystem parsing, privileged helpers, software updates, and compositor or PipeWire control boundaries.
