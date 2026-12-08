# Command line and MCP server

`diskray-cli.exe` (a console program, shipped beside `diskray.exe`) uses the same scanning engine:

```
diskray-cli C:\tmp --depth 2 --min 1G --files 10   # indented tree + largest files
diskray-cli C:\tmp --depth 1 --json                # the same as JSON
diskray-cli C: --csv --min 100M > c.csv            # CSV export (see below)
diskray-cli update                                 # install the latest release
diskray-cli update --check                         # only check for one
diskray-cli mcp                                    # MCP server (stdio)
```

`diskray-cli --help` lists every option.

## CSV export

`--csv` (or **Export** in the app, top right, or *Export to CSV…* on a folder's right-click menu)
writes one row per folder and per file of 256 MB or more, parents before children, biggest first:

```
path,type,size,size_on_disk,files,folders,small_files_size,modified,note
"C:\Users",folder,412345678901,409876543210,812345,95432,0,2026-12-08T08:58:32Z,
```

- `size`, `size_on_disk`: bytes; `files`, `folders`: everything below, at any depth;
- `small_files_size`: the files under 256 MB lying directly in the folder (diskray keeps only the
  bigger ones one by one);
- `modified`: the latest change of anything inside, UTC;
- `note`: `unreadable` for a folder Windows refused to open (its content is missing, so the scan is
  incomplete there).

Headers stay in English whatever the language. `--min 100M` (in the app: *Only items of 100 MB or
more*) drops the small rows: a whole drive goes from hundreds of thousands of rows to a few
thousand, which a chat assistant reads much more easily. `--at D:\Games` exports one folder of the
scan. The file written by the app starts with a UTF-8 byte order mark so that Excel reads accents.

## MCP or CSV?

- **An assistant running on your PC** (Claude Code, Codex CLI, Cursor, Claude Desktop…): use the
  MCP server below. The assistant asks for the levels it needs, as it needs them, and gets fresh
  numbers; nothing to export or attach.
- **A chat in the browser**, or a model that cannot reach your disks: export a CSV (with a minimum
  size) and attach it.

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
