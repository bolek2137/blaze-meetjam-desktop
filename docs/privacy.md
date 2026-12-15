# Blaze Meetjam privacy policy

Blaze Meetjam is self-hosted software. The project does not operate a central
analytics service and does not sell user data.

The desktop and web applications communicate only with the services needed
for the features being used:

- The configured Blaze server for sign-in, files, release downloads, update
  checks, chat, and voice signalling.
- The configured STUN/TURN servers to establish voice/video connectivity.
  Other call participants receive the media needed for the call.
- Google, only when a user explicitly starts Google sign-in.
- GitHub release infrastructure when a user follows a download link or the
  desktop updater retrieves a release manifest/artifact configured by the
  server operator.

Server operators control their own logs, retention, accounts, and recordings.
Voice recordings, when enabled by a server operator, remain on that server.
For a deployment operated by someone else, that operator's privacy policy
also applies.

The desktop app may contact the configured update endpoint at startup and
when checking for updates. It does not include third-party advertising or
analytics SDKs.