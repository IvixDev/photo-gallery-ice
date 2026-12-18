<div align="center">

<img src="public/icon.svg" width="96" alt="Galería de Fotos icon">

# Galería de Fotos

**A self-hosted, Google Photos–style gallery for the photos and videos that live on your own PC.**
Browse them on the desktop, and from your phone or any other device at home over your Wi-Fi.
No cloud, no uploads, no accounts.

[**⬇ Download for Windows**](https://github.com/IvixDev/photo-gallery-ice/releases/latest) · [Features](#features) · [Install](#install) · [How it works](#how-it-works) · [Build from source](#build-from-source)

<img src="docs/timeline.png" alt="Timeline grouped by year, month and day, with the year/month index on the right">

</div>

> The interface is in Spanish. The screenshots use computer-generated sample images.

## Why

I keep years of photos and videos on a local drive, and I wanted the Google Photos experience
(a fast timeline, albums, a good viewer and phone access) **without** sending everything to the cloud.
Galería de Fotos points at a folder on your PC, shows everything in it as a timeline, and serves
it on your home network so you can open it from your phone's browser by scanning a QR code.

It started as an Electron + Node.js app and was rewritten in **Rust** with **Tauri**: the app is
now a single ~15 MB executable (instead of ~460 MB of `node_modules`), and scanning a library of
~23,000 files went from ~850 ms to ~130 ms.

## Features

- **Timeline by year, month and day**, newest first, with a draggable year bar and a collapsible
  **year → month index** to jump anywhere.
- **Categories (albums)**: event folders such as `07 - Trip to Rome (July)` and separate collections
  appear as albums with their dates, and stay out of the main timeline. Private albums can be **hidden**
  in a collapsed section (`hiddenCategories` in `config.json`).
- **Move photos between categories**, create a new category from a selection, or take photos out
  of a category back to the timeline. Files are really moved on disk, and every move can be undone.
- **Viewer** for photos and videos: videos fit the window, an info panel, EXIF orientation is respected,
  and arrow keys on the PC. On a phone, **the photo follows your finger** with the next one sliding in beside
  it, a flick is enough to change photo, and swiping down closes it, as in Google Photos.
- **Filter**: all / photos only / videos only.
- **Your own trash**: deleting moves files to a `Papelera` folder inside the folder you chose, keeping their
  folder structure. Nothing is ever permanently deleted, and **Restore** puts files back where they were.
- **Phone and other devices**: a QR code (or a copyable link) with a private key opens the gallery on
  any device on the same network. Phones get lightweight 2048 px versions of the photos.
- **Video thumbnails out of the box**, taken by Windows itself (the same ones File Explorer shows).
- **Fast with big libraries**: a virtualized grid, thumbnails generated in the background and cached on disk,
  and HTTP range requests for video streaming.
- **Updates itself**: **Buscar actualizaciones** downloads the new version from GitHub, checks it and restarts.
- **Selection** with long-press, <kbd>Ctrl</kbd>/<kbd>Shift</kbd>+click, or a whole day or month at once.
- Runs in the **system tray**: closing the window keeps the server running for your phone.

<table>
  <tr>
    <td width="62%"><img src="docs/categories.png" alt="Categories view"></td>
    <td><img src="docs/mobile.png" alt="Timeline on a phone"></td>
    <td><img src="docs/mobile-index.png" alt="Year/month index on a phone"></td>
  </tr>
</table>

<img src="docs/viewer.png" alt="Photo viewer">

## Install

Requires **Windows 10 or 11** (64-bit). The WebView2 runtime it uses comes with Windows.

1. Download **`Galeria-de-Fotos.exe`** from the [latest release](https://github.com/IvixDev/photo-gallery-ice/releases/latest).
   You can put it in any folder; it doesn't need to be installed.
2. Your browser may warn that the file **"could be dangerous"** or **"isn't commonly downloaded"**: see
   [Download warnings](#download-warnings) below and keep the file.
3. Run it. The app isn't code-signed, so Windows SmartScreen may warn you: click **More info → Run anyway**.
4. On the welcome screen, click **Elegir carpeta** (choose folder) and pick the folder with your photos and videos.
   The app only reads it: nothing is copied or uploaded.

Video thumbnails work out of the box, using the video codecs installed in Windows. **Optionally**, install
[FFmpeg](https://ffmpeg.org/download.html) (`winget install Gyan.FFmpeg`) and the app will use it instead, which
covers formats Windows can't read. FFmpeg is only looked up in the folders on your `PATH`: an `ffmpeg.exe`
that happens to sit next to the app (in Downloads, say) is never run.

### Download warnings

Browsers and Windows warn about any program that isn't digitally signed and hasn't been downloaded by many
people yet. It's the usual case for new open-source projects, not a sign that anything is wrong. To keep it:

| Where | What to click |
| --- | --- |
| **Microsoft Edge** | On the download, **···** → **Keep** → **Show more** → **Keep anyway** |
| **Google Chrome** | In the downloads list, **Keep** (or **Keep dangerous file**) |
| **Windows SmartScreen** (when you run it) | **More info** → **Run anyway** |

Each release is built by GitHub Actions from this repository and signed by GitHub
([build provenance](https://docs.github.com/actions/security-guides/using-artifact-attestations)). With the
[GitHub CLI](https://cli.github.com/) you can check that your download is exactly what GitHub built from this code:

```powershell
gh attestation verify .\Galeria-de-Fotos.exe -R IvixDev/photo-gallery-ice
```

Or compare its SHA-256 with the `.sha256` file attached to the
[release](https://github.com/IvixDev/photo-gallery-ice/releases/latest):

```powershell
Get-FileHash .\Galeria-de-Fotos.exe -Algorithm SHA256
```

This signature proves where the file comes from, but it isn't a Windows code-signing certificate, so the
warnings above still appear.

You can also build it yourself from this source code: see [Build from source](#build-from-source).

### Open it on your phone or another PC

1. In the app, click **Ver en otro dispositivo** (view on another device) in the sidebar.
2. Turn on **Permitir el acceso desde otros dispositivos** (allow access from other devices). Until you do, the
   app only listens on the PC itself. The first time, Windows Firewall asks: allow it on **private networks**, and
   make sure your home Wi-Fi is set to *Private* in Windows settings (not *Public*).
3. On a **phone**, scan the QR code with the camera. On **another PC**, click **Copiar enlace** (copy link)
   and open the link in its browser.
4. The device stays authorized **until the app is restarted on the PC**: the key is new every time the app
   starts, so after a restart scan the code again. **Cambiar la clave** (change the key) shuts every device out at once.

Both devices must be on the same network, and the app must be running on the PC (it can sit in the tray).

> [!WARNING]
> **For home use.** The connection between devices is plain HTTP, not encrypted: anyone on the same network
> could read the photos that are being viewed. Turn network access on only on networks you trust (your home
> Wi-Fi), never on public Wi-Fi.

### Update the app

From version 1.3.0, **Buscar actualizaciones** (check for updates) in the sidebar looks for a newer version. If
there is one, **Actualizar y reiniciar** downloads it, checks it, swaps the `.exe` and opens the app again in a few
seconds. Your photos, trash and settings aren't touched; phones need to scan the QR code again, as after every start.

It only works on the PC, and the app must be in a folder you can write to. If the new version can't start, the
current one stays. With 1.2.0 or older, download the new `.exe` once and put it in place of yours.

### Change folder or quit

- **Cambiar carpeta** (change folder) in the sidebar picks a different library.
- Closing the window hides it to the tray. To quit completely, right-click the tray icon → **Salir** (quit).

## How it works

### Folder layout

Any folder works, but the app understands this common layout (the one it was built for):

```
My Photos\
├── 2024\                              ← year folders
│   ├── 03 - Marzo\                    ← month folders → timeline
│   ├── 07 - Trip to Rome (Julio)\     ← "MM - Name (Month)" → event category
│   └── Sin fecha\                     ← undated → end of that year
├── Favourites\                        ← a top-level folder that isn't a year → collection
├── IMG_20240409_194716.jpg            ← loose files → timeline, by date
└── Papelera\                          ← the app's trash (created when needed, never shown as a category)
```

Each library has its own trash. Version 1.2.0 kept a single trash next to the app: on first start, each file
in it moves back into the trash of the library it came from.

- **Timeline:** everything in year/month folders and loose files in the root.
- **Categories:** event folders inside a year, and top-level folders that aren't a year.
- **No year folders?** If the timeline would be empty (for example, a `Pictures` folder with only
  subfolders), every photo is shown in the timeline by date, and the folders still appear as categories.
- **Dates** come from the file name when it contains one (`2024-04-09 19.47.16`, `IMG_20240409_194716`,
  `PXL_…`, `20240409_194716`, WhatsApp `IMG-20240409-WA0001`…). Otherwise the file's modified date is used.
- Month names in folders are read in Spanish (`01 - Enero` … `12 - Diciembre`).

### Architecture

The app is a single Rust executable: a [Tauri 2](https://tauri.app/) window (WebView2) that shows the
page served by its own local [axum](https://github.com/tokio-rs/axum) web server, the same one phones use.

The code follows a **hexagonal architecture** (ports and adapters), so new features or a different
front end can be added without touching the rules of the library:

```
            ┌──────────── inbound adapters ────────────┐
            │  http (axum): API, files, security       │
            │  desktop (Tauri): window, tray           │
            └──────────────────┬───────────────────────┘
                               ▼
            ┌──────────── application ─────────────────┐
            │  LibraryService: read folder, settings   │
            │  TrashService:   trash, restore          │
            │  Organizer:      move, undo              │
            │    └─ share LibraryState (in memory)     │
            │  Access: per-launch key, network switch  │
            │  Updater: find, check, install versions  │
            └──────┬─────────────────────────┬─────────┘
                   ▼                         ▼ ports (traits)
            ┌── domain ──────────┐   ┌──── outbound adapters ───────────┐
            │ dates & time zones │   │ fs_store       files on disk     │
            │ folder naming      │   │ settings_json  config.json       │
            │ catalog: timeline  │   │ thumbs         images & video    │
            │ and categories     │   │ timezone       Windows time zone │
            │ versions           │   │ system         File Explorer     │
            │ (pure, no I/O)     │   │ github         published versions│
            │                    │   │ self_update    swap the .exe     │
            └────────────────────┘   └──────────────────────────────────┘
```

- **domain** is plain Rust with no I/O, including its own calendar and time-zone arithmetic (no date crate).
- **application** only talks to the outside through the traits in `ports.rs`, so it's tested against a
  temporary folder with fakes for the rest. Its three services share `LibraryState`, the library in memory:
  the folder is read from disk once (at startup, after choosing another folder, or with **Volver a leer el
  disco**); deleting, restoring and moving only look at the files involved and rebuild the timeline in memory
  (about 50 ms for 23,000 files). Files added outside the app appear after **Volver a leer el disco**.
- **main.rs** is the composition root: it builds the adapters and hands them to the application.

| Route | |
| --- | --- |
| `/api/*` | library, categories, trash, move, setup, network access |
| `/thumb/:id` | thumbnails (generated and cached on disk) |
| `/view/:id` | 2048 px previews for remote devices |
| `/media/:id` | originals, with Range support for video |
| `/*` | the web UI, embedded in the executable |

- **Backend:** Rust, Tauri 2 (window, tray, single instance), axum + [tokio](https://tokio.rs/),
  `tower-http` (static files with range requests, gzip).
- **Images:** `jpeg-decoder` (fast DCT-scaled JPEG decoding for thumbnails), `image`,
  `kamadak-exif` (orientation). Video frames come from the Windows Shell thumbnail API
  (`IShellItemImageFactory`, via the `windows` crate), or from FFmpeg when it's installed.
- **Frontend:** plain HTML, CSS and JavaScript (ES modules, no framework or build step): a virtualized grid
  (IntersectionObserver + fixed-size chunks), hash routing and touch gestures. It's embedded in the binary with `rust-embed`.
- **Other:** `qrcode` (SVG QR codes), `if-addrs` (LAN addresses), `rfd` (native folder picker),
  `ureq` (the update download, with Windows' own TLS).

### Security & privacy

- Nothing leaves your network, and there are no accounts, telemetry or cloud. The app only goes online when you
  press **Buscar actualizaciones**: it asks GitHub for the latest version and sends nothing about you or your photos.
- **Updates** come only from this repository's releases, over HTTPS, and are installed only if the size and SHA-256
  match what GitHub publishes. Older versions are never offered, and other devices can't start an update.
- Network access is **off by default**: the server only listens on `127.0.0.1` until you turn it on, and turning
  it off disconnects every device at once.
- The PC itself always has access. Other devices need the private key in the QR code or link,
  which is then kept in an HTTP-only cookie. The key is random, **new every time the app starts**, and only
  kept in memory (never written to disk). **Cambiar la clave** makes a new one at any time.
- The connection is plain HTTP: it's meant for a home network you trust (see the warning above).
- Requests are only accepted for `localhost`, IP addresses and the PC's own name, which blocks DNS-rebinding
  attacks from web pages. Changes must be JSON requests from the app's own pages (no cross-site requests), and every
  response carries a strict Content-Security-Policy and anti-framing headers.
- The trash index and `config.json` are written atomically (temporary file + rename). Everything that moves files or
  reads the whole disk runs one at a time, so the PC and a phone acting at once can't overwrite a photo or lose track
  of it. A damaged trash index is set aside, never overwritten.
- Remote devices can browse, move and send photos to the trash, but they can't change the library folder,
  open files on the PC, or see the QR code.
- Files are never permanently deleted by the app. Paths read from the trash index are checked, so a tampered
  index can't make the app move files outside the trash or the library.
- **Memory limits:** files over 300 MB and images over 200 megapixels are refused before decoding, the decoders
  have their own allocation caps, and all decoding shares a memory budget, so a huge or malformed image can't
  exhaust the PC's memory.
- **FFmpeg** is only taken from the `PATH`, never from the app's folder or the current folder.

### Configuration

`config.json` is created automatically: next to the executable if one is already there (portable mode),
otherwise in `%LOCALAPPDATA%\GaleriaDeFotos\`. Thumbnails are cached in a `data` folder next to it.

| Key | Default | Meaning |
| --- | --- | --- |
| `libraryRoot` | *(chosen on first run)* | Folder with your photos and videos |
| `port` | `3737` | Port of the local server; the next free one is used if it's busy |
| `trashFolderName` | `Papelera` | Name of the trash folder inside the library |
| `hiddenCategories` | `[]` | Category names shown only in the collapsed "Ocultas" (hidden) section |
| `lanAccess` | `false` | Whether other devices on the network can connect (the switch in *Ver en otro dispositivo*) |
| `dataDir` | `data` next to the config | Where thumbnails and previews are cached |

## Build from source

You need [Rust](https://rustup.rs/) (MSVC toolchain) and the
[Visual Studio C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/).

```powershell
git clone https://github.com/IvixDev/photo-gallery-ice.git
cd photo-gallery-ice\src-tauri
cargo build --release
# → target\release\galeria.exe
```

For development without a window: `galeria.exe --server` runs only the server, and you open
http://127.0.0.1:3737 in a browser. The `GALERIA_CONFIG` environment variable points the app at a different
`config.json`, which is handy for test libraries.

```
e2e/                    tests of the web UI (Playwright)
public/                 web UI: index.html, styles.css, js/ (ES modules)
src-tauri/src/
  main.rs               composition root: builds everything and starts the window or the server
  lib.rs                the crate's map
  domain/               time.rs, naming.rs, model.rs, catalog.rs, version.rs (pure, unit tested)
  ports.rs              the traits the application needs from the outside
  application/          library.rs, trash.rs, organizer.rs (the services), state.rs (library in memory),
                        access.rs (key), updater.rs, desktop.rs, settings.rs
  adapters/
    http/               router, security (Host, origin, key), api, files, remote access, updates
    desktop.rs          Tauri window and tray
    fs_store.rs         files on disk
    settings_json.rs    config.json
    thumbs/             thumbnails, decoding limits, video frames
    timezone.rs         Windows time zone rules
    system.rs           File Explorer, folder picker
    github.rs           published versions and their download
    self_update.rs      swapping the running .exe and restarting
src-tauri/tests/        integration tests (trash, moves, updates, HTTP security)
```

### Tests and releases

- **Rust** (`src-tauri/src` and `src-tauri/tests`): the domain rules, the three services against a temporary
  folder (including a check that no operation reads the whole folder again and that what's in memory always
  matches the disk), updates (altered downloads, older versions, swapping a running `.exe`), and the HTTP security
  layer.
- **Web UI** (`e2e/`, [Playwright](https://playwright.dev/) in Microsoft Edge): the real server on a generated
  library, on a PC and a phone screen. Timeline, filter, categories, viewer, swipes, trash, moving, undo, updating, and
  that the Content-Security-Policy blocks nothing.

```powershell
cd src-tauri
cargo test --release
cargo build --release
cd ..
npm ci
npm run test:e2e
```

GitHub Actions runs both on every push, then a release build. Pushing a version tag (`v1.3.0`) builds
the `.exe` on GitHub's machines and attaches it to a release with its SHA-256 and a signed
[build provenance](https://docs.github.com/actions/security-guides/using-artifact-attestations), so you can
check that a download was built from this repository:

```powershell
gh attestation verify Galeria-de-Fotos.exe -R IvixDev/photo-gallery-ice
```

## License

[MIT](LICENSE) © IvixDev
