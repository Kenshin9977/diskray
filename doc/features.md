# Features

Everything diskray does, by topic. Press **?** in the app for the list of shortcuts.

## Opening a drive or a folder

- **Sidebar**: local drives, **All drives**, WSL distributions, or any folder typed in **Folder**.
  It also holds the selection, the clean-up ideas and the file types; the view, the colour, the
  export and the **settings** (gear) are at the top right.
- **Drag and drop** a folder or a drive onto the window (a file: its folder). A diskray started as
  administrator does not receive drops from a normal Explorer (a Windows rule).
- **Explorer right-click** (installer option, checked by default): *Scan with diskray* on a
  folder, the background of an open folder or a drive. On Windows 11 it is under *Show more
  options*.
- **Command line**: `diskray.exe C:`, `diskray.exe D:\Videos`, or `diskray.exe ::all` for all
  local drives.
- **Taskbar**: the scan's progress shows on the taskbar icon (share of the used space already read
  for a whole drive, a moving bar for a folder).

### All drives

Local drives (not removable, not network) are scanned at the same time, one thread per disk, and
shown under a single root. Drives already scanned (kept in memory or saved) are taken as they are
and then checked against the NTFS change journal: only the others are scanned (with C: and K:
already known, 17 s instead of 42 s here). *Rescan* scans every drive again.

## The map

- A treemap with a soft relief (dimmed van Wijk cushions), drawn once into a texture: eight hues of
  the same intensity (one per top-level folder), one pixel of space between files, small files
  hatched, names and sizes readable (black or white text depending on the background).
- A folder that weighs 90 % or more of its parent joins the parent's header
  (`Program Files (x86) › Steam › steamapps`).
- On hover, the branch under the cursor stays sharp and the rest fades.
- **View** (top right): *Map*, *Rings* (one ring per level, four levels) or *Bands* (one row per
  level).
- **Colour** (top right): *By folder*; **By age** (last modification, from grey for recent to
  bright amber past five years) to spot what has been sleeping for years, the age also written in
  the large boxes so the information is not carried by colour alone; or **Change over time** (see
  below). A legend sits in the corner of the map.
- **Displayed size** (settings): file size or size on disk, switched instantly (NTFS compression,
  sparse files, OneDrive online-only files).
- The tree on the right, collapsible, follows the map; the parents of what is shown stay pinned at
  the top (click one to go back up to it).

## Moving around

| Action | Mouse | Keyboard |
|---|---|---|
| Select | click | arrows (neighbouring box; in rings and bands: sibling, parent, child) |
| Enter a folder | double-click (0.18 s zoom, off if Windows animations are off) | Enter |
| Parent folder | | Backspace |
| History | mouse back / forward buttons | Alt+← / Alt+→ |
| Preview (sizes, files, date, heaviest content) | | Space |
| Rename (name selected without its extension) | | F2 |
| Text size (kept in `%APPDATA%\diskray\zoom.txt`) | Ctrl+wheel | Ctrl+plus, Ctrl+minus, Ctrl+0 |
| Rescan the folder shown | | F5 |

Right-click: zoom, open in Explorer (or the default file manager), show in Explorer, copy the path,
preview, refresh this folder, export to CSV, exclude from scans, rename, selection, delete.

## Filter and search

**Ctrl+F** opens the bar above the map. What does not match fades without the map moving, and the
list of matches leads to each one (↑ ↓ Enter, blinking outline). Terms combine:

| Term | Matches |
|---|---|
| `steam` | names that contain *steam* |
| `"Temp"` | the exact name |
| `*.mp4\|*.mkv` | patterns; `\|` means *or* |
| `>1GB`, `<500MB` | size |
| `>2y`, `<3months` | older, newer than |
| `:empty` | folders without any file (except those that could not be read) |
| `:duplicates` | files of 256 MB and more with the same size, to confirm by hash |

A folder matches by its name, a file by its name or the name of a parent folder; the small files of
a folder (*[files]*) by their main extension. Keywords and units are understood in the four
languages (`>1Go`, `>2ans`, `:doublons`…). For duplicates, the oldest copy counts as the original
and the others are listed as extra copies. Only files of 256 MB and more are kept one by one in the
tree: that is where the space to win is.

**Select all** puts the matches in the selection (200 at most; for duplicates, the copies only).

### Duplicates, confirmed

`:duplicates` first lists *likely* copies: big files of exactly the same size, whatever their name.
**Verify by hash** then reads them in the background (progress in the status bar, cancellable):
three 1 MiB samples per file first, which sets most different files apart in a blink, then a
SHA-256 of the whole file for the rest. Only identical files stay, now *confirmed*. OneDrive
online-only files are not read (that would download them), nor files locked or changed since the
scan; the status bar says how many.

### Empty folders

`:empty`, then **Delete empty folders**: each folder is checked again on disk and removed from the
bottom up. A folder that holds a file, a junction or a symbolic link (which diskray never follows)
is kept, as are `Windows`, `Program Files`, `ProgramData`, `$Recycle.Bin`, `System Volume
Information` and `Recovery`. The deletion is permanent (there is nothing in them to lose).

## Clean-up ideas and file types

- **Clean-up ideas** (sidebar): `node_modules`, caches, `Temp`, `Windows.old`, the Recycle Bin,
  files of 1 GB and more, nothing changed for 2 years, archives and disk images, big duplicate
  files. One click filters the map.
- **File types**: extensions ranked by size over the whole scan (every file, small ones included);
  one click shows them on the map. In a subfolder the list covers that folder only, as an estimate:
  files of 256 MB and more are counted exactly, the small files of a folder all count for its main
  extension.

## Selection and deletion

- **Selection** (M, Ctrl+click or Shift+click; in the tree, Shift+click takes the whole range of
  rows): mark several items, read their total in the sidebar, then send them all to the Recycle Bin
  or delete them for good with a single confirmation. Del and Shift+Del on a marked item act on the
  whole selection.
- **Del**: Recycle Bin. **Shift+Del**: delete for good (with confirmation). The tree and the map
  update without a rescan.
- **Restore** (or Ctrl+Z), for 10 s after a Recycle Bin deletion, puts everything back, like
  *Restore* in Explorer.

### When a deletion fails

A window says why and what the risk is:

- the program that keeps the file open (Restart Manager, no admin needed);
- `pagefile.sys`, `swapfile.sys` and `hiberfil.sys` used by this Windows, or left by another
  installation (an old system disk, for instance: safe to delete);
- `X:\Windows` or `X:\Program Files` of an old Windows (TrustedInstaller files);
- administrator rights, and Windows files that should not be forced.

Depending on the case: **Retry**, **Relaunch as admin**, open the virtual memory settings, or copy
the command (`powercfg /hibernate off`, `takeown` + `icacls`). As administrator, **Force delete**
does it all in one pass with a percentage: the administrator's restore privilege opens and deletes
each item whoever owns it, without changing permissions (permanent; junctions are removed without
going into them). For Windows files, the confirmation warns before deleting.

## Coming back to a drive

- **Instant**: diskray keeps the tree of the last 6 drives or folders (with the view, the selection
  and the expanded folders) and checks it against the NTFS change journal (USN), which is readable
  without admin. If nothing changed, the tree is exact; otherwise only the changed folders are read
  again, and new folders scanned. If the journal has wrapped, or on a drive without one (FAT,
  exFAT, network, images), the tree stays on screen during a new scan in the background.
- **Compressed**: kept trees are compressed (all of C: goes from 53 MB to 12 MB and back in 0.1 s).
- **Across launches**: they are also saved in your profile (`%LOCALAPPDATA%\diskray\scans`) so a
  drive reopens without waiting the next time. Setting *Keep between launches* (on by default), and
  a button to delete them. Scans made as administrator are neither saved nor loaded; a damaged file
  is ignored. The uninstaller removes them.
- Slow work (decompression, reading from disk, clean-up ideas, compression) runs in the background:
  switching quickly between drives does not freeze the window. A reopened tree is checked only after
  0.4 s on screen, and at most once every 5 s.
- **F5** rescans only the folder shown and grafts the result into the tree (at the root: a full
  scan). File type totals are not updated by a partial refresh.

## Change over time

With *Keep between launches* on, diskray also keeps one saved scan per day for each drive or
folder, the last six. **Colour › Change since …** compares the tree on screen with one of them,
folder by folder by name: orange grew (the brighter, the more), blue shrank, purple is new, grey did
not move. The tooltip gives the difference (*+12.4 GB since 2026-12-01*), the legend the total for
the folder shown.

## Excluded folders

In the settings, **Excluded folders** takes full paths (`D:\Backups`) or folder names, with `*`
if needed (`node_modules`, `*.cache`). They are neither walked nor counted nor shown, in the app,
the command line and the MCP server alike (`%APPDATA%\diskray\exclusions.txt`, one rule per line).
*Exclude from scans* on a folder's right-click menu adds it. Adding one removes it from the tree on
screen at once; removing one shows the folder again at the next scan.

## CSV export

**Export** (top right) writes the folder shown as a CSV, everything or only what weighs 100 MB or
more; *Export to CSV…* on the right-click menu does the same for any folder. Columns and uses:
[Command line and MCP](command-line.md#csv-export). For an assistant running on the same PC, the
MCP server is simpler: no file to attach.

## Linux: WSL and .vhdx images

WSL distributions (read from the registry) appear in the sidebar; a `.vhdx` can also be scanned by
its path or with the right-click *Scan contents (ext4)*.

- The image is read directly: the VHDX container by [`vhdx-core`](https://crates.io/crates/vhdx-core),
  ext4 by [`ext4-view`](https://crates.io/crates/ext4-view) (read-only, no `unsafe`). Whole disk or
  first ext4 partition (MBR/GPT). Ubuntu (5,900 folders, 9.4 GB): 1.1 s.
- Recent WSL lets its .vhdx be read while running: the latest writes may be missing, as the status
  bar says.
- If the .vhdx is locked, or for `\\wsl.localhost\<distro>`: the network share is walked instead
  (1.7 s here), skipping `/proc`, `/sys`, `/dev`, `/run` and `/mnt` at the root. Slower, root's
  folders unreadable, and Windows drives mounted by WSL counted; the app says so.
- Images are read-only: deletion is off.

## Everything else

- **Inaccessible folders**: a link in the status bar lists them with the reason Windows gives
  (*Access denied*…), grouped by cause, copyable. The scan is incomplete there, and the CSV export
  marks them `unreadable`.
- **Links**: the GitHub and Ko-fi icons at the top right lead to the source code (issues and ideas
  welcome) and to a page to support the project.
- **Languages**: Français, English, Español, Deutsch, Português (Brasil), Русский, 日本語, 简体中文
  ([add one or fix one](../CONTRIBUTING.md#translations): a single text file). A text not yet
  translated shows in English. Chinese, Japanese and Korean file names are drawn with Windows' own
  fonts (Microsoft YaHei, Yu Gothic for the Japanese interface, Malgun Gothic), mapped from disk
  rather than loaded in RAM. Windows' language by default, a choice in the
  settings (kept in `%APPDATA%\diskray\langue.txt`); units and separators follow the language. The
  command line and the MCP server follow the same setting.
