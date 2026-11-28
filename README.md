# Live Preview for Zed

Start and stop a local static preview server with live reload from HTML code actions. The extension downloads a native server binary for the current platform; users do not need Node.js, Python, Rust, or a separate runtime.

## Use

Open an HTML file and invoke **Editor: Toggle Code Actions**. Choose **Start Live Preview**. The server binds to `127.0.0.1`, opens the default browser, and reloads pages after project files change. Invoke Code Actions again to stop it or open the running preview.

### Recommended shortcut

Use **Ctrl+Alt+O** on Windows/Linux or **Cmd+Option+O** on macOS. Merge [`keymap-snippet.json`](keymap-snippet.json) into your Zed keymap file (`zed: open keymap file`). The shortcut opens Code Actions only in HTML editors; choose **Start Live Preview** or **Stop Live Preview** from the list. Zed extensions cannot register user keybindings automatically, so this is a one-time keymap change.

The server prefers port 5500 and checks through port 5510 if that port is already occupied. If all of those ports are busy, it asks the operating system for an available port. Zed shows the address and any startup errors in a notification. The server serves files from the Zed worktree root and shows a file listing if the root has no `index.html`.

## Install for development

1. Install Rust using rustup.
2. Build and publish a GitHub release tagged `v0.1.2`. The release workflow builds the Windows x64, Linux x64, and macOS ARM64 server binaries.
3. In Zed, open the Extensions view, choose **Install Dev Extension**, and select this directory.
4. Open an HTML file, invoke **Editor: Toggle Code Actions**, and select **Start Live Preview** (or add the recommended shortcut above).

After publication in the Zed extension registry, end users install the extension in Zed. Zed compiles its small WebAssembly loader, which downloads the matching native binary from the latest GitHub release on first use.

## Publishing

The registry currently requires a public GitHub repository, a valid license, manual testing in Zed, and a pull request to `zed-industries/extensions`. Zed maintainers review the pull request before the extension becomes available in the store. The existing registry already has a LiveServer extension, so a separate submission may be considered duplicate; the maintainers may ask for improvements to be contributed upstream instead.
