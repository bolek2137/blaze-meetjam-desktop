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

The desktop client does not record calls or collect analytics. It sends
audio/video only to the Blaze server configured for the call. The client also
stores its local settings and session cookies on the device.

The server can record calls only when the server operator explicitly sets
`[voice] recording_enabled = true`. Recording is disabled by default. When it
is disabled, no new recordings are written, the Recordings UI is hidden, and
recording playback/deletion endpoints are disabled. Disabling recording does
not delete existing files; the operator must remove them from the configured
recording directory.

When recording is enabled for debugging, the server writes mixed Ogg/Opus
files to the configured recording directory. Room administrators can play or
delete recordings from the joined room, and the server operator controls
retention. For a deployment operated by someone else, that operator's privacy
policy also applies.

The desktop app may contact the configured update endpoint at startup and
when checking for updates. It does not include third-party advertising or
analytics SDKs.