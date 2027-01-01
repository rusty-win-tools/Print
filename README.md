<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Print: Manage printers, queues, booklets and labels"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Print</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Print/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Print/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Print/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Print/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>

Manage printers, queues, booklets and labels.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Print/releases/latest/download/Print-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Print/releases/latest/download/Print-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Print/releases/latest/download/Print-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Print/releases/latest/download/Print-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Print** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Print.exe`. Keep `rusty-print-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Print.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Print-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Print/releases/latest/download/SHA256SUMS.txt) from the same release.

## Using Print

Use **Printers** and **Queue** for Windows devices. **Booklet**, **Pages** and
**Labels** prepare print-ready sheets even when no printer is installed.

### Printers and queue

**Printers** reads installed local printers and connected Windows queues. Choose
a printer to see its driver, port, reported state and job count. Use the filter
to find a name, port or driver. Open **Queue** to see documents, job IDs, owner,
status and page counts. Select a job to see its position, submitted time (UTC)
and spool size. **Refresh** (`F5`) asks Windows again. **Live** refreshes the
printer and queue views every 10 seconds. Driver status can be delayed or
missing; a dash means the page count is unknown, not zero pages.

All changes require confirmation. **Set as default** changes the Windows
default, not just the current app. Pausing or resuming an entire queue affects
other users and may require Manage printers permission. Pause, resume, restart
or cancel an individual job only if authorized. Print rechecks its identity
before sending a command. A restarted job may reprint pages. Cancellation
cannot recall pages already sent to the device. Windows, the driver and your
permissions determine which commands succeed.

### Open and arrange documents

- Choose **Booklet** or **Pages**. **Open** (`Ctrl+O`) replaces the document
  list; **Add**, dropping files, Rusty Hub and Workset inputs append. Use
  arrows to change file order or `×` to remove a file from the layout. These
  operations reset the page selection and never edit the sources.
- Open unprotected multipage PDFs supported by Windows.Data.Pdf, or PNG,
  JPEG (`.jpg`, `.jpeg`), BMP, WebP and TIFF (`.tif`, `.tiff`). Images use
  the first frame, honor orientation when available and flatten transparency
  onto white. Limits: 64 files, 128 MiB combined, 256 source/selected pages;
  images up to 40 megapixels, 24,000 pixels per edge and 256 MiB decoded.
  Scans, fonts, annotations and forms appear as rendered by Windows. Encrypted
  files, unusual page dimensions and unsupported codecs may fail.
- Pages are numbered from 1 across files. Leave **Pages** blank for all, or
  enter a sequence such as `1,3-6,9,8-7`. Repeats and descending ranges are
  allowed. Select A4 or US Letter and a margin in mm **per page slot**. Each
  image or PDF page scales proportionally to fit without cropping.
- **Pages** places 1, 2 or 4 pages per side in reading order. Two-up uses
  landscape; 1 and 4 use portrait. Choose one-sided, long-edge or short-edge
  duplex. **Booklet** lays out one folded stack, not consecutive two-up
  pages: an eight-page selection becomes `8 | 1`, `2 | 7`, `6 | 3`, `4 | 5`.
  Blanks are appended to a multiple of four. Right binding swaps the two
  slots on each side. Optional printed marks indicate the fold.
- Use **Previous**, **Next** or the side number to inspect each physical
  front/back. Zoom the preview to check detail. For booklets use landscape,
  **duplex / flip on short edge**, then nest the sheets with the first outermost
  and fold at the center. Test a short document before a large run.

### Compose labels

1. Open **Labels**. In **Manual**, type one multiline block per label with a
   blank line between blocks. Or open/drop a single `.csv` separately from
   documents. CSV must be UTF-8, comma-delimited, up to 2 MiB, with 1–64
   unique nonempty column names (no braces) and up to 2,000 data rows.
   Quoted commas, quotes and line breaks are supported.
2. CSV mode initially inserts the first three headers. Edit the merge text,
   for example `{Name}` on the first line and `{City}, {State} {Zip}` on the
   second. Field names are case-sensitive. Use **Append column** or type
   fields directly, and `{{` / `}}` for literal braces. Formulas and nested
   fields are not evaluated. Missing fields, blank records and overflow stop
   output. Expanded text is limited to 4 KiB per record and 1 MiB per CSV.
3. Choose a built-in sheet or **Customize dimensions**. Enter rows, columns,
   label width/height, left/top paper margins and horizontal/vertical pitch in
   mm. Pitch is the origin-to-origin distance, **including** any gap. Save
   up to 32 named reusable sheet presets. Only the geometry is stored.
4. **First position** starts at 1 in the upper left, across rows and then down.
   It skips used positions on the first sheet. **Copies each** repeats each
   record before the next. Maximum: 2,000 labels and 256 sheets. Text has
   2 mm padding, wraps at spaces and shrinks to 6 pt if necessary. The app
   uses Segoe UI or a bundled fallback. Unsupported glyphs produce errors;
   complex-script shaping and bidirectional layout are not supported.
5. Blue guides are preview-only. **Print label borders** adds real outlines
   to occupied cells. Check alignment using plain paper before loading stock.

### Export, print and data handling

**Export PDF** (`Ctrl+S`) creates a new file with one rasterized page per
imposed side, at 300 dpi, up to 192 MiB of image data. Documents use high
quality JPEG; labels use lossless compression. Text isn't searchable. Existing
files are not overwritten. If printing the PDF elsewhere, choose actual size
(100%), one PDF page per side and the indicated duplex mode. Don't reapply
booklet or n-up layout. PDF viewer preferences are hints only. For printers
without automatic duplex, use the PDF and the printer's manual duplex workflow.

**Print** (`Ctrl+P`) shows a confirmation with the selected device, stock and
sheet count. **Print now** submits one copy through the Windows GDI print path
using per-job settings; it doesn't change driver defaults. Paper or duplex
rejection stops the job. Hardware margins may clip content, and driver-specific
features can affect scale, color or output order. Disable additional driver
imposition or scaling. A successful submission is not proof of physical output.
Check the queue before retrying after a failure or cancellation.

Document snapshots, label text, CSV values and print previews stay in memory;
close the app to discard them. There is no upload or cloud rendering. Windows
may contact network printers and spool servers when reading queues, sending
commands or printing. The OS and printer control retention of submitted jobs.
Exports are written only to your chosen folder. Appearance, the session lock,
saved Worksets and custom `label-sheets.json` live under
`%LOCALAPPDATA%\Rusty\Print.WinUI`. Worksets store paths, not document content.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

To reuse inputs, drop them into the app first. **Attach last drop** adds up to
64 local paths to a draft. Saving records the paths in plain text, not the files
or unsaved changes. Review the list and use **Open inputs in this view** to send
it through the normal drop handler. Existing format and item limits still apply.
Removing a workset never removes source files.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Print.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyPrint.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Print.exe` in the build output. Keep `rusty-print-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build

Use stable Rust with the MSVC toolchain, Visual Studio C++ build tools and the Windows SDK. Run `cargo test --locked` and `cargo clippy --locked --all-targets -- -D warnings`.

For a native WinUI build, run `.\release.ps1 -Architecture x64` or `.\release.ps1 -Architecture arm64` with the corresponding Rust target and MSVC libraries installed. Run tests on the target architecture when cross-compiling.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
