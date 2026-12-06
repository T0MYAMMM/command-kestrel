# Security policy

Command Kestrel runs on your own machine, binds to 127.0.0.1 and can run
system-changing actions after you approve them, so security reports matter.

## Reporting a vulnerability

Please do not open a public issue. Use GitHub's private vulnerability reporting
(**Security → Report a vulnerability** on the repository page) with steps to
reproduce, the affected platform and version (`kestrel version`).

Only the latest release gets security fixes. You can expect a first reply within
a week. Fixes are released as a new version and noted in the release notes.

## Scope

In scope: anything that lets another process, website or user trigger an action,
read data through the HTTP API from outside 127.0.0.1, bypass the approval step,
or run a different command than the one shown in the Review dialog.

Out of scope: issues that need an attacker who already runs code as your user.
