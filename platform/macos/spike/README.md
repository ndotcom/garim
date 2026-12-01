# Host-start spike (ADR-0012 rule 2)

`HostStartAgent` and its launchd plist template test whether the camera extension's Darwin notification `me.netwalk.garim.reader-arrived` can start a user agent through `LaunchEvents`.
This lives only on the branch `spike/b1-host-start` and is never merged.
`scripts/build.sh` builds the agent unsigned next to `Garim.app`; nothing here installs or registers anything.
The hands-on procedure is the maintainer's note `b1-host-start-procedure.md`.
