# Screenshots

Every page at 1440 × 960, English. Click an image for full size.

The Linux, macOS and Windows pictures come from GitHub's own runners (the
manual `Screenshots` workflow), so they show a fresh machine with little
history. The WSL pictures come from a real laptop; pages that list personal
folders, processes or log entries are left out for that machine.

To take your own: start the dashboard, then
`python scripts/screenshots.py --name <platform>` (needs
`pip install -r scripts/screenshots-requirements.txt` and
`python -m playwright install chromium`).

## Windows + WSL2

| Command center | Memory | Review |
|---|---|---|
| [![WSL: Command center](screenshots/wsl-command.jpg)](screenshots/wsl-command.jpg) | [![WSL: Memory](screenshots/wsl-memory.jpg)](screenshots/wsl-memory.jpg) | [![WSL: Review dialog](screenshots/wsl-review.jpg)](screenshots/wsl-review.jpg) |
