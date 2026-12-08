<p align="center">
  <img src="assets/diskray-256.png" width="128" height="128" alt="diskray icon: a treemap in blue, green, ochre and violet crossed by a coral ray">
</p>

<h1 align="center">diskray</h1>

<p align="center">
  <b>See what fills your disks in seconds, and get the space back safely.</b>
</p>

<p align="center">
  A disk space analyzer for Windows. A whole drive becomes one map where the biggest things are the
  biggest boxes; clean-up ideas point at what can go; a deletion that fails tells you why. No
  administrator rights needed, under 150 MB of RAM for five million files.
</p>

<p align="center">
  <a href="https://github.com/Kenshin9977/diskray/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/Kenshin9977/diskray?style=flat-square&color=f07a66"></a>
  <a href="https://github.com/Kenshin9977/diskray/releases"><img alt="Downloads" src="https://img.shields.io/github/downloads/Kenshin9977/diskray/total?style=flat-square&color=f07a66"></a>
  <a href="https://github.com/Kenshin9977/diskray/actions/workflows/build.yml"><img alt="Build" src="https://img.shields.io/github/actions/workflow/status/Kenshin9977/diskray/build.yml?style=flat-square"></a>
  <br>
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue?style=flat-square">
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-b7410e?style=flat-square">
  <img alt="Platform: Windows 10 and 11 x64" src="https://img.shields.io/badge/platform-Windows%2010%20%C2%B7%2011%20x64-555?style=flat-square">
  <a href="CONTRIBUTING.md#translations"><img alt="Languages: English, French, Spanish, German, Brazilian Portuguese, Russian, Japanese, Simplified Chinese; help translate" src="https://img.shields.io/badge/languages-EN%20%C2%B7%20FR%20%C2%B7%20ES%20%C2%B7%20DE%20%C2%B7%20PT%20%C2%B7%20RU%20%C2%B7%20%E6%97%A5%E6%9C%AC%E8%AA%9E%20%C2%B7%20%E4%B8%AD%E6%96%87-2b2d31?style=flat-square"></a>
</p>

<p align="center">
  <a href="https://github.com/Kenshin9977/diskray/releases/latest"><img alt="Download diskray" src="https://img.shields.io/badge/Download-diskray-f07a66?style=for-the-badge&logo=github&logoColor=white" height="40"></a>
</p>

<p align="center">
  <img src=".github/assets/diskray-map.png" width="860" alt="diskray showing a 1.8 TB drive as a map: games in blue, videos in green, photos in ochre, projects in violet, backups in pink, each folder a box sized by what it weighs">
  <br>
  <sub>A 1.8 TB demo drive: games, videos, photos, projects and backups, each box as big as what it holds</sub>
</p>

- **The whole drive at a glance**: every folder is a box as big as the space it takes, nested inside
  its parent, so the 60 GB you forgot about cannot hide. Hover a box for its path, size and age;
  double-click to zoom in.
- **Fast, without admin**: all of C: (5.4 million files) in 13 to 23 s without administrator
  rights, where WizTree needs 405 s. As administrator, diskray reads the NTFS master file table
  directly: 5.6 s.
- **Back in an instant**: a drive you already scanned reopens at once, even after a restart. diskray
  keeps the tree, compressed, and asks the NTFS change journal what changed since; only those folders
  are read again.
- **Clean-up ideas**: `node_modules`, caches, `Temp`, `Windows.old`, files of 1 GB and more,
  nothing touched for two years, archives and disk images, big duplicate files. One click lights them
  up on the map. Duplicates can be confirmed by hash, and empty folders removed in one click (a
  folder holding a junction or a link is left alone).
- **What grew since last week**: diskray keeps one scan per day (the last six). *Colour › Change
  over time* paints what grew in orange, what shrank in blue and what is new in purple.
- **Ask an AI**: an assistant running on your PC (Claude Code, Codex, Cursor…) asks diskray's
  [MCP server](doc/command-line.md#mcp-server) directly, no export needed. For a chat in the
  browser, **Export** writes a CSV to attach: one row per folder, full path, sizes in bytes.
- **Deletion that explains itself**: when Windows refuses, diskray says which program holds the file,
  whether that `pagefile.sys` belongs to an old Windows, and what to do, down to a one-click forced
  delete as administrator. Recycle Bin deletions can be undone for 10 seconds.
- **Light**: 145 MB of RAM with all of C: on screen. Only folder totals and files of 256 MB and
  more are kept, 48 bytes per folder.

## Four more ways to look

<table>
  <tr>
    <td width="50%"><img src=".github/assets/diskray-change.png" alt="The map coloured by change since a scan a week earlier: a new game and new recordings in purple, the rest grey, legend +91.5 GB"></td>
    <td width="50%"><img src=".github/assets/diskray-rings.png" alt="The same drive as rings: each ring one level deeper, games filling the right half"></td>
  </tr>
  <tr>
    <td><b>Change over time</b>: what is new or grew since last week's scan (+91.5 GB here).</td>
    <td><b>Rings</b>: one ring per level, to see how deep the space goes.</td>
  </tr>
  <tr>
    <td><img src=".github/assets/diskray-age.png" alt="The map coloured by age: old photos, backups and downloads in bright amber, recent games and recordings in grey"></td>
    <td><img src=".github/assets/diskray-cleanup.png" alt="The clean-up idea Nothing changed for 2 years: 365 items, 575 GB lit, the rest faded"></td>
  </tr>
  <tr>
    <td><b>By age</b>: bright amber has not changed in five years or more.</td>
    <td><b>Clean-up ideas</b>: <i>Nothing changed for 2 years</i> lights up 575 GB.</td>
  </tr>
</table>

## Download

From the [latest release](https://github.com/Kenshin9977/diskray/releases/latest)'s assets
(Windows 10 or 11, x64; signed), take either:

- **The installer**, `diskray-<version>-x64-setup.exe`: installs for your user only, no
  administrator rights, in `%LocalAppData%\Programs\diskray`, with a Start menu entry, an optional
  *Scan with diskray* entry in Explorer's right-click menu, and an uninstaller.
- **The portable zip**, `diskray-<version>-x64.zip`: unzip it anywhere and run `diskray.exe`.
- **With Cargo**: `cargo install diskray` builds `diskray` and `diskray-cli` from
  [crates.io](https://crates.io/crates/diskray) (unsigned, so it does not update itself).

Either way, diskray then updates itself from the releases, after checking the download's checksum and
signature (see [Updates and network](doc/updates-and-network.md)).

## Use

Pick a drive in the sidebar, drop a folder on the window, or right-click a folder in Explorer.
Top right: the view (map, rings, bands), the colour, the CSV export and the settings (language,
displayed size, excluded folders, saved scans, updates). Then:

| | |
|---|---|
| Double-click, Enter | zoom into a folder (Backspace: back up) |
| Space | preview: sizes, files, date, heaviest content |
| Ctrl+F | filter or search: `steam`, `*.mp4\|*.mkv`, `>1GB`, `>2y`, `:duplicates` |
| M, Ctrl+click | add to the selection, then delete it all at once |
| Del, Shift+Del | Recycle Bin, delete for good |
| F5 | rescan the folder shown |
| ? | every shortcut |

**All drives** scans every local disk at once and shows them side by side. WSL distributions and
`.vhdx` images are read too.

## Documentation

| Page | What is in it |
|---|---|
| [Features](doc/features.md) | views and colours, moving around, the filter syntax, clean-up ideas, duplicates and empty folders, selection and deletion, change over time, excluded folders, CSV export, WSL |
| [Command line and MCP](doc/command-line.md) | `diskray-cli`, CSV export, the MCP server for AI agents (and when a CSV is enough), environment variables |
| [Updates and network](doc/updates-and-network.md) | the update check, what stays on your computer |
| [Performance](doc/performance.md) | measurements, how scanning works with and without admin, what was tried |

## Building

```
cargo build --release
target\release\diskray.exe            # pick a drive on the left
target\release\diskray.exe C:         # scan a drive or a folder right away
target\release\diskray.exe ::all      # all local drives
```

Rust stable, Windows only. A copy you build yourself is unsigned and does not update itself.

## Contributing

Issues and pull requests are welcome. **Translations need no Rust**: each language is one text file
in [`locales`](locales), and a new language is one new file. See
[CONTRIBUTING.md](CONTRIBUTING.md#translations).

## License

MIT, see [LICENSE](LICENSE).
