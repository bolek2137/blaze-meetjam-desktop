# SignPath application and setup

Apply at <https://signpath.org/apply>. The application must be submitted by
the project owner; the release automation cannot create a SignPath account or
accept its terms on your behalf.

## Application details

- Project name: **Blaze Meetjam**
- Public source repository: <https://github.com/bolek2137/blaze-meetjam-desktop>
- Website: <https://blaze.pl>
- License: **GNU AGPL-3.0** (OSI-approved)
- Downloads: <https://blaze.pl/downloads>
- Artifact to sign: `Blaze_Meetjam.exe` (built as `blaze-desktop.exe`)
- Artifact format: Windows PE, Authenticode
- Build: `.github/workflows/signpath-windows.yml` builds the Tauri Windows
  target in GitHub Actions and submits it through SignPath's GitHub
  connector, which supplies the origin verification required for open-source
  release signing.
- Code signing policy: [code-signing-policy.md](code-signing-policy.md)
- Privacy policy: [privacy.md](privacy.md)

Short description:

> Blaze Meetjam Desktop is the Windows client for a self-hosted voice-chat
> application. The Tauri shell uses the Blaze web audio stack in WebView2 and
> adds native Google sign-in and global push-to-talk. This repository contains
> the complete source needed to build the signed desktop executable.

## After approval

1. Create a SignPath project with slug `blaze-meetjam` using the public
   source repository and a `release-signing` signing policy with manual
   approval, trusted-build-system verification, and origin verification.
   Restrict releases to `main`.
2. Upload `.signpath/artifact-configurations/blaze-meetjam-exe.xml` as the
   `blaze-meetjam-exe` artifact configuration.
3. In the GitHub repository, add the `SIGNPATH_API_TOKEN` secret and the
   `SIGNPATH_ORGANIZATION_ID` variable. The API token should belong to a CI
   user with submitter permissions.
4. Run the **Sign Windows release with SignPath** workflow in GitHub
   Actions with the prepared version. Approve the signing request in
   SignPath and download the signed-exe artifact.
5. The maintainer's release tooling verifies the signed exe, packages it
   with `WebView2Loader.dll`, recalculates the zip/file hashes, signs
   `latest.json` with the project's Ed25519 update key, runs tests, and
   publishes the release.

The GitHub Actions build is intentionally the production signing path:
SignPath Foundation requires origin verification for open-source release
signing, which a local API upload cannot provide.