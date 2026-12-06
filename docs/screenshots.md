# Screenshots

A selection of pages at 1440 × 960, English: the Command center and Memory on every
platform, plus the Review dialog on Windows + WSL2. Click an image for full size.

The Linux, macOS and Windows pictures come from GitHub's own runners (the
manual `Screenshots` workflow), so they show a fresh machine with little
history. The WSL pictures come from a real laptop; pages that list personal
folders, processes or log entries are left out for that machine.

To take your own of every page: start the dashboard, then
`python scripts/screenshots.py --name <platform>` (needs
`pip install -r scripts/screenshots-requirements.txt` and
`python -m playwright install chromium`).

## Windows + WSL2

| Command center | Memory | Review |
|---|---|---|
| [![WSL: Command center](screenshots/wsl-command.jpg)](screenshots/wsl-command.jpg) | [![WSL: Memory](screenshots/wsl-memory.jpg)](screenshots/wsl-memory.jpg) | [![WSL: Review dialog](screenshots/wsl-review.jpg)](screenshots/wsl-review.jpg) |

## Linux

| Command center | Memory |
|---|---|
| [![Linux: Command center](screenshots/linux-command.jpg)](screenshots/linux-command.jpg) | [![Linux: Memory](screenshots/linux-memory.jpg)](screenshots/linux-memory.jpg) |

## macOS

| Command center | Memory |
|---|---|
| [![macOS: Command center](screenshots/macos-command.jpg)](screenshots/macos-command.jpg) | [![macOS: Memory](screenshots/macos-memory.jpg)](screenshots/macos-memory.jpg) |

## Windows (no WSL)

| Command center | Memory |
|---|---|
| [![Windows (no WSL): Command center](screenshots/windows-command.jpg)](screenshots/windows-command.jpg) | [![Windows (no WSL): Memory](screenshots/windows-memory.jpg)](screenshots/windows-memory.jpg) |
