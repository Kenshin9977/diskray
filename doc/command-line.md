# Command line and MCP server

`diskray-cli.exe` (a console program, shipped beside `diskray.exe`) uses the same scanning engine:

```
diskray-cli C:\tmp --depth 2 --min 1G --files 10   # indented tree + largest files
diskray-cli C:\tmp --depth 1 --json                # the same as JSON
diskray-cli update                                 # install the latest release
diskray-cli update --check                         # only check for one
diskray-cli mcp                                    # MCP server (stdio)
```

`diskray-cli --help` lists every option.

## MCP server

`diskray-cli mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server, so an AI
agent can find out where the space goes without walking folders itself. It exposes `scan`,
`children`, `largest_files` and `inaccessible`.

It keeps scans in memory for the session: only the first call on a drive costs a scan, the next ones
(on that path or below) are instant; `refresh: true` forces a new scan.

In Claude Code:

```
claude mcp add diskray --scope user -- "%LOCALAPPDATA%\Programs\diskray\diskray-cli.exe" mcp
```

An open session keeps the exe locked: to rebuild it, rename `diskray-cli.exe` first (Windows lets
you rename a running exe).

## Environment variables

| Variable | Effect |
|---|---|
| `DISKRAY_THREADS` | number of scanning threads (default: half the logical cores, between 4 and 16, on SSD; 24 on hard disks) |
| `DISKRAY_NO_MFT=1` | never read the master file table, always walk folders |
| `DISKRAY_NO_UPDATE=1` | no update check |
| `DISKRAY_BENCH=<file>` | append a line of measurements to the file and close the app when the scan ends |
| `DISKRAY_SLOW_FRAMES=<file>` | note every frame that takes more than 30 ms |
