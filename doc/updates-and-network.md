# Updates and network

diskray's only connection is the update check. At startup it asks, in the background, for the latest
release of [Kenshin9977/diskray](https://github.com/Kenshin9977/diskray/releases). If it is newer, a
banner says so under the top bar:

- **Install** downloads `diskray.exe` and `diskray-cli.exe` (only those present beside the running
  exe) and checks them: their SHA-256 must match `SHA256SUMS.txt`, and their Authenticode signature
  must be valid and come from the same publisher as the running exe. A copy you built yourself is
  unsigned, so it never updates itself.
- Nothing is touched before the checks are over. The old exes are then renamed to `*.old` (Windows
  allows it even while they run) and the new ones take their place. diskray windows and MCP servers
  already open keep running the old version until they restart, and the `*.old` files are deleted at
  the next launch.
- **Restart now** relaunches diskray on the same folder; otherwise the new version starts next time.
  For an installed copy, the version shown in *Installed apps* follows.
- From the command line: `diskray-cli update` installs, `diskray-cli update --check` only checks.

To turn the check off: untick **Updates > Check at startup** in the sidebar (saved in
`%APPDATA%\diskray\mises-a-jour.txt`), or set the environment variable `DISKRAY_NO_UPDATE=1`.

## What stays on your computer

- Settings, in `%APPDATA%\diskray`: language, text size, update check, *Keep between launches*.
- Saved scans, in `%LOCALAPPDATA%\diskray\scans` (only if *Keep between launches* is on, and never
  for scans made as administrator): the tree of folders with their sizes and dates, compressed.
  **Delete saved scans** in the sidebar removes them, and so does the uninstaller.
