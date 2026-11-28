# Live Preview for Zed

[English](README.en.md) · [Русский](README.ru.md) · [Home](README.md)

Live Preview starts a small static web server for the current Zed project, opens it in your default browser, and reloads the page when project files change. It is designed for plain HTML, CSS, JavaScript, and other static assets.

End users do **not** need Node.js, Python, Rust, or another runtime. The extension downloads the matching native server binary from this repository's latest GitHub release the first time its language server starts.

## Features

- Start, stop, restart, reopen, or check the preview through HTML code actions. Stop and restart remain available in the menu even if the extension cannot detect the running state.
- Automatically open the preview URL in the operating system's default browser.
- Live reload after files are added, changed, or removed.
- Bind only to `127.0.0.1`; the server is intended for local development.
- Prefer port `5500`, then try `5501` through `5510`, then ask the OS for an available port.
- Serve `index.html` or `index.htm` by default. If neither exists, show a project file listing.
- Inject the reload script into served HTML responses without changing files on disk.
- Work without a project `index.html`; open the listing and select a page.

## Requirements and supported platforms

- Zed with extension support.
- An internet connection on first use so Zed can download the binary from GitHub Releases.
- The current release workflow publishes these binaries:
  - Windows x86_64 (MSVC)
  - Linux x86_64 (GNU)
  - macOS ARM64 (Apple Silicon)

The extension has target mappings for Linux ARM64 and macOS x86_64, but the release workflow does not currently publish those assets. Those combinations are therefore not available from the current release.

## Install

### From the Zed Extensions Gallery

1. Open Extensions in Zed with `Ctrl+Shift+X` on Windows/Linux or `Cmd+Shift+X` on macOS.
2. Search for **Live Preview** and install it.
3. Open a project folder and an HTML file.

If **Live Preview** is not listed in your gallery yet, the extension is not available to install from the registry on your Zed version/account. Use the development installation steps below while the registry submission is pending.

### Install a local development copy

1. Install Rust via [rustup](https://rustup.rs/) and the native C/C++ build toolchain required by Rust for your OS.
2. Clone this repository, or download and extract its source code.
3. In Zed, open the Extensions view, select **Install Dev Extension**, and choose the repository directory containing `extension.toml`.
4. Wait for Zed to compile the extension. The native server executable is downloaded from GitHub when the HTML language server starts.

## Start and stop the preview

1. Open an HTML file in the project you want to preview and focus its editor.
2. Open the command palette and run **Editor: Toggle Code Actions**. Zed's default shortcut is `Ctrl-.` on Windows/Linux or `Cmd-.` on macOS.
3. Select **Start Live Preview**. Zed displays the URL and opens it in your default browser.
4. Open Code Actions again to manage the server. **Stop Live Preview** and **Restart Live Preview** remain in the menu; while running, the first action changes to **Open Live Preview in Browser** and **Show Live Preview Status** is available.

The project root is the Zed worktree root. The server does not run build commands or compile framework projects. For Vite, React, Vue, or other build-based apps, use that framework's own development server; this extension serves static files as they exist on disk.

## Optional shortcut: Ctrl+Alt+O

Zed extensions cannot add user keybindings as part of installation. To add a convenient shortcut once:

1. Open the command palette and run **zed: open keymap file**.
2. The keymap is a JSON array. Add the object below as another array item; keep any existing items. Do not paste a second top-level array into the file.
3. Save the file. If Zed does not apply it immediately, restart Zed.

```json
{
  "context": "Editor && extension == html",
  "bindings": {
    "ctrl-alt-o": "editor::ToggleCodeActions"
  }
}
```

On macOS, use `cmd-alt-o` instead of `ctrl-alt-o` (Option is `alt` in Zed keymap syntax):

```json
{
  "context": "Editor && extension == html",
  "bindings": {
    "cmd-alt-o": "editor::ToggleCodeActions"
  }
}
```

You can also copy the complete example from [`keymap-snippet.json`](keymap-snippet.json). The user keymap is stored at `%APPDATA%\Zed\keymap.json` on Windows and `~/.config/zed/keymap.json` on Linux. Zed's command **dev: open key context view** can help diagnose a keybinding that does not fire.

## Server behavior

- The listener uses loopback address `127.0.0.1`, not a LAN/public interface.
- The server serves from the canonical Zed project/worktree root and rejects paths that resolve outside that root.
- `node_modules`, `.git`, `.zed`, and `.live-preview` directories are omitted from file listings and change watching.
- Reload detection polls the project for file metadata about every 700 ms. Browser reload uses Server-Sent Events.
- Supported content types include HTML, CSS, JavaScript, JSON, SVG, common images, text, and WOFF fonts; other files are served as `application/octet-stream`.
- The server process is managed by the extension's language server. Closing or restarting that language server stops servers it owns.

## Troubleshooting

### No Live Preview action appears

- Confirm that an **HTML** file is open and its editor is focused.
- Run **Editor: Toggle Code Actions** from the command palette. The custom shortcut is optional and must be added to your user keymap.
- Check that Live Preview is installed in **zed: extensions**. On first use, Zed must be able to download a release binary from GitHub.
- If it is still missing, restart Zed and inspect the language server logs from the status bar's language server menu.

### The browser does not open

- Check the notification in Zed for the local URL, then open that URL manually.
- Confirm your operating system has a default browser configured.
- The extension binds only to `127.0.0.1`; use the exact address shown in the notification.

### The page is empty or returns Not Found

- Make sure the opened file is inside the Zed worktree. The server root is the worktree root, not the folder containing the currently selected HTML file.
- If there is no root `index.html` or `index.htm`, open the file listing and click the desired HTML page.
- This server does not execute Node scripts, server-side code, or framework build pipelines.

### The page does not reload

- Keep the preview tab connected and check that edits are saved to files inside the project.
- Hard-refresh the page once to reconnect its live-reload event stream.
- Files under the ignored directories `.git`, `node_modules`, `.zed`, and `.live-preview` are excluded from reload watching.

### Port conflicts

The server tries ports `5500` to `5510` in order and then an OS-selected free port. Use the URL shown in Zed instead of assuming port `5500`.

## Development and checks

The Rust project contains two parts: a small WebAssembly extension loader (`src/lib.rs`) and the native language-server/static-server executable (`src/main.rs`). Only extension developers need Rust and the platform build tools.

```powershell
cargo fmt --all -- --check
cargo check --locked --features native-server --bin live-preview-lsp
cargo test --locked --features native-server --bin live-preview-lsp
```

To build the Zed WebAssembly extension locally, install the `wasm32-wasip1` target and build the library:

```powershell
rustup target add wasm32-wasip1
cargo build --locked --target wasm32-wasip1 --lib
```

## Releases and publishing

- The GitHub Actions workflow runs when a `v*` tag is pushed. It builds the native server binaries and attaches them to a GitHub Release.
- The extension loader fetches the latest non-prerelease release and selects the matching asset. Publish binaries before relying on a new extension version.
- Zed's extension gallery is a separate registry. Publishing there requires a submission to the [Zed extensions registry](https://github.com/zed-industries/extensions) and maintainer review; creating a GitHub release alone does not add the extension to the gallery.

## License

See [LICENSE](LICENSE).

