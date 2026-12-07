# How it stays fast and light

## Measurements

C:, 3.5 TB, 733,993 folders, 5.4 million files, without admin:

| | Time | Peak RAM | RAM afterwards |
|---|---|---|---|
| WizTree (CLI, without admin) | 405 s | 2.6 GB | — |
| WizTree (admin, MFT) | 42 s | — | — |
| diskray, first scan (cold cache) | 22–23 s | 162 MB private | 145 MB private with the map shown (tree: 47.5 MB) |
| diskray, later scans (warm cache) | 13 s | same | same |
| diskray as admin (MFT) | 5.6 s | 177 MB | |
| diskray, back on a drive already scanned | instant | | |
| diskray, reopening a saved scan at the next launch | ~2 s | | |

The first scan reads NTFS metadata from the disk; Windows then keeps it cached in RAM as long as
nothing claims the memory, hence the 13 s of repeated scans.

On a hard disk, walking folders costs a head movement per folder (~4–6 ms): E: (WD Green, 94,000
folders) takes 280 s, F: (9,500 folders) 59 s. As administrator, the same disks are read through the
master file table in seconds (see below).

## Walking folders (without admin)

- Folders are read in blocks of 64 KB (`GetFileInformationByHandleEx`, `FileFullDirectoryInfo`):
  hundreds of entries per system call, the size on disk comes for free, and only the names of
  folders and big files are converted to UTF-8.
- The final tree is built during the walk (no intermediate tree), in fixed-size blocks: nothing is
  copied while it grows.
- Files are **not** kept one by one: only per-folder totals, plus files of 256 MB and more. The small
  files of a folder form a virtual child *[files]* computed on the fly (folder size − children). A
  folder costs 48 bytes; its main extension fits in the node's padding.
- Only the names of the folders still to read are kept during the walk, not their paths.
- 12 threads by default on SSD (half the logical cores, between 4 and 16): beyond that, contention
  costs more than it brings. 24 on hard disks, which reorder pending reads themselves.
  `DISKRAY_THREADS` changes it.
- Subfolders are walked in the order of their MFT record number (NTFS, ReFS): a hard disk's head
  sweeps the MFT instead of jumping around.

### What was tried (2026-11-29, cold cache, `examples/walkbench.rs`)

| E: hard disk, average of 2 runs | Time |
|---|---|
| Before (12 threads, directory order) | 389 s |
| Sorted by MFT number, 12 threads | 320 s |
| **Sorted + 24 threads (kept)** | **280 s (−28 %)** |
| Sorted + 4 / 48 / 64 threads | 469 / 339 / 349 s |
| Sorted + opening relative to the parent | 321 s (no gain) |

On C: (SSD, warm cache, 4 runs) every variant takes 14.7 s: neither sorting, nor a 1 MB buffer, nor
relative opening (`NtCreateFile` + `RootDirectory`) changes anything, and 24 threads is slower
(18.9 s). Cold, C: varies from 25 to 61 s from one run to the next (Windows reloads its cache right
after the purge): unusable for comparisons. Ruled out after research: asynchronous directory queries
(little support in NTFS), IoRing (no directory read operation), a service installed as admin.

`walkbench <target> <label>` (run as admin) empties Windows' cache then walks the target;
`WALKBENCH_WARM=1` keeps the cache.

## Reading the MFT (admin, `src/mft.rs`)

A whole NTFS drive with admin rights → the master file table is read directly; otherwise (a folder,
FAT/exFAT, no admin) folders are walked. Without admin the app says so during the scan (*~7× faster
as admin*, ~30× on a hard disk, depending on the disk type detected) with a **Relaunch as admin**
button; the status bar, the command line and the MCP server mention it too. `DISKRAY_NO_MFT=1`
forces the walk.

Measured cold, after purging the cache:

| | Walk (cold / warm) | MFT (cold / warm) |
|---|---|---|
| C: NVMe, 6.6 GB of MFT | 45.7 s / 14.1 s | **6.4 s / 3.3 s** (2 GB/s) |
| E: hard disk, 1.4 GB of MFT | 331 s | **11.3 s** (124 MB/s) |

The counts agree (E: 1,082,005 files against 1,083,159). On C:, the MFT finds 5.23 M files against
5.46 M for the walk: hard links (WinSxS, git objects shared between clones…) are counted once, in the
folder of their first name.

## Coming back without rescanning (`src/usn.rs`, `src/tree/pack.rs`, `src/saved.rs`)

- Trees of the last 6 drives or folders are kept and checked against the NTFS change journal (USN).
  The journal is readable without admin through the drive's root; only the folders it names are read
  again (`scan_shallow`, `graft_shallow`).
- Kept trees are compressed in the background: columns split into byte planes, node numbers stored
  as differences, then Windows' own XPRESS Huffman compressor. All of C: (738,000 nodes): 53 MB →
  11.7 MB in 0.22 s, back in 0.11 s.
- The same bytes, with the journal position and a checksum, are saved to
  `%LOCALAPPDATA%\diskray\scans`, so a drive reopens in about 2 s at the next launch instead of 14 s.

## Rendering

OpenGL (glow): far lighter than wgpu on an NVIDIA card (78 MB idle against 386 MB with DX12). Icons
are drawn, no emoji font.

`examples/uibench.rs <drive>…` times the clean-up ideas, five filters, compression and the merge of
all drives on real drives, to catch a regression.

## Ideas

- Read the MFT and decode it in parallel (reading and decoding overlap).
- As admin, scan a folder through the volume's MFT (today: a walk).
- Count hard links once when walking folders.
- Live updates (`ReadDirectoryChangesW`).
- Software rendering, to go under ~70 MB idle.
- Compare two scans: a map coloured by what grew or shrank. Saving a scan already costs little;
  showing the differences is the work left.
