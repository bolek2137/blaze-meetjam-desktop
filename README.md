# Blaze Meetjam Desktop

Windows desktop client for [Blaze Meetjam](https://blaze.pl), a self-hosted
voice-chat and file-sharing application.

This repository contains the complete source code needed to build the
`Blaze_Meetjam.exe` desktop client. The Blaze server is a separate, self-hosted
component and is not part of this repository or the signed desktop binary.

## License

GNU Affero General Public License v3.0. See [LICENSE](LICENSE).

## What the client does

- Loads the Blaze web client in WebView2; WebRTC, audio devices, and voice
  processing remain in the web application.
- Provides a native window, tray menu, and global push-to-talk hook.
- Uses the system browser for Google sign-in with OAuth 2.0 Authorization
  Code + PKCE. The desktop app never receives Google access or refresh
  tokens.
- Exits when the window close button is used; the tray menu also provides
  **Show Blaze Meetjam** and **Quit**.

## Build

The CI signing build uses Ubuntu with the MinGW cross toolchain:

```bash
sudo apt-get install mingw-w64 libwebkit2gtk-4.1-dev libayatana-appindicator3-dev \
  librsvg2-dev libssl-dev libxdo-dev patchelf
rustup target add x86_64-pc-windows-gnu
cargo build --release --manifest-path src-tauri/Cargo.toml \
  --target x86_64-pc-windows-gnu --locked
```

The resulting executable is
`src-tauri/target/x86_64-pc-windows-gnu/release/blaze-desktop.exe`.
It is copied to `Blaze_Meetjam.exe` when the portable release is assembled.
Versions before this rename used `Blaze Voice.exe`; remove that old
installation before installing the new one.

For a native Windows development build, install the MSVC toolchain and
WebView2 Evergreen Runtime, then run:

```powershell
npm install
npm run build
```

## Signing and privacy

- [Code signing policy](docs/code-signing-policy.md)
- [Privacy policy](docs/privacy.md)
- [SignPath application/setup notes](docs/signpath-application.md)

Free code signing provided by [SignPath.io](https://about.signpath.io),
certificate by [SignPath Foundation](https://signpath.org).

## Releases

Signed portable builds and the update manifest are published at
<https://blaze.pl/downloads>. The desktop updater verifies the manifest
signature, archive hash, and every extracted file hash before installing.