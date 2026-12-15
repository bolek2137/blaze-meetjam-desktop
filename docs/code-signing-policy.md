# Code signing policy

Blaze Meetjam Desktop release binaries are signed through SignPath Foundation's
open source code signing program. The required attribution is:

**Free code signing provided by [SignPath.io](https://about.signpath.io),
certificate by [SignPath Foundation](https://signpath.org).**

## Scope

- The signed artifact is `Blaze_Meetjam.exe`, built from this repository's
  `src-tauri` sources by the GitHub Actions workflow. The executable filename uses an underscore for signing and
  distribution; older builds used `Blaze Voice.exe`.
- Microsoft's `WebView2Loader.dll` is a third-party system component and is
  not re-signed by the Blaze project.
- The server-side Blaze application is not part of the signed desktop
  binary and is maintained separately.
- The portable zip and every file listed in `latest.json` are hashed after
  Authenticode signing. The update manifest is signed with the project's
  separate Ed25519 update-signing key.
- Release signing requests require manual approval.

## Team roles

- Committers and reviewers: [@bolek2137](https://github.com/bolek2137)
- Approvers for signing requests: [@bolek2137](https://github.com/bolek2137)

Only the repository owner may approve a production signing request. External
contributions must be reviewed before they are merged.

## Privacy policy

See [privacy.md](privacy.md).