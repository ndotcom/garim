# Automatic update on macOS: precedents (2026-12-11)

Scope: how other updaters protect against a compromised release channel,
when they check and install, how they verify and swap a new app bundle,
and what they do on failure. Read for ADR-0029, which cites this note by
section ("note, D2"). Garim's own code is not described here; the ADR
cites the repository's files by path.

Every source was read at the commit, tag or date given below, through
the GitHub API or the vendor's page; file and line refer to that pin.
Quotes are one line each. From AGPL-3.0 and MPL-2.0 sources only ideas
are taken; no code is copied from any of them.

## Pins

| Project | Pin | Licence |
| --- | --- | --- |
| Sparkle (source, part B) | `sparkle-project/Sparkle@57b57fe39c54` | MIT-style (its LICENSE file) |
| Sparkle (source, part D and the idle search) | `sparkle-project/Sparkle@ab7d71291238df6e0492143b120c9b696a35f603` (tag 2.10.1) | as above |
| Sparkle documentation | `sparkle-project/sparkle-project.github.io@961b2683a383` | not recorded |
| TUF specification | `theupdateframework/specification@e2bc7d83d074` (spec date 2026-10-08) | not recorded |
| Signal Desktop | `signalapp/Signal-Desktop@9ba3cfacff19` | AGPL-3.0 |
| Tauri updater plugin | `tauri-apps/plugins-workspace@dbddc283052e` | MIT/Apache-2.0 |
| Tauri documentation | `tauri-apps/tauri-docs@c1b1b0143334` (`src/content/docs/plugin/updater.mdx`) | MIT |
| Firefox | `mozilla-firefox/firefox@c2d0c09e1578` | MPL-2.0 |
| Omaha | `google/omaha@c3e428cce2af` | Apache-2.0 |
| Chromium (part B) | `chromium/chromium@f5a29469d0e8` | BSD-3-Clause |
| Chromium (part D) | `chromium/chromium@7de1c8e612b0` | BSD-3-Clause |
| Homebrew | `Homebrew/brew@555f92abda69` | BSD-2-Clause |
| OBS Studio | `obsproject/obs-studio@069b13f5a7b5` | GPL-2.0 |
| KeePassXC | `keepassxreboot/keepassxc@2bc4c186808a` | not recorded |
| Mullvad VPN app | `mullvad/mullvadvpn-app@07e0df24d894` | GPL-3.0 |
| GitHub documentation | `github/docs@6c6156e23d1f` | CC-BY-4.0 |
| Squirrel.Mac | `Squirrel/Squirrel.Mac@4ad097499fab` | MIT |
| electron-updater | `electron-userland/electron-builder@cbc5a2b4e20c` | MIT |
| Electron | `electron/electron@23bdf02a8c8c` | MIT |
| Stats | `exelban/stats@8f748c2f34bea7aee8b98c04d04ac4877dfb109b` | MIT |
| Rectangle | `rxhanson/Rectangle@99bfa5487867cea10961594d59a051359b0cc195` | MIT |
| MonitorControl | `MonitorControl/MonitorControl@7cfe64500d19cbbcbf82121a91c826f658a403bd` | MIT |
| Maccy | `p0deje/Maccy@4f63376667ef8f104f3e211d615551b1983df0ef` | MIT |
| Apple | "Installing System Extensions and Drivers"; "Customizing the notarization workflow" (`security/customizing-the-notarization-workflow`); "Hardened Runtime"; `NWPath.isConstrained`, `NWPath.isExpensive`; `URLSessionConfiguration.allowsConstrainedNetworkAccess`; [`NSUpdateSecurityPolicy`](https://developer.apple.com/documentation/bundleresources/information-property-list/nsupdatesecuritypolicy); [WWDC22 session 10096](https://developer.apple.com/videos/play/wwdc2022/10096/) | read 2026-12-11 |

Links take the form
`https://github.com/<project>/blob/<pin>/<file>#L<line>`. The Sparkle
documentation's files are `documentation/index.md`,
`documentation/customization/index.md`,
`documentation/gentle-reminders/index.md`,
`documentation/publishing/index.md` and
`documentation/security-and-reliability/index.md` of its pin.

## Part B. Trust, defaults and when to install

### B1. Protecting against a compromised release channel

- **Sparkle 2.** The EdDSA key is in the developer's login keychain:
  `documentation/index.md:95` "It will generate a private key and save
  it in your login Keychain on your Mac"; `:111` "we recommend keeping
  the keys inside your Mac's keychain"; `:88` "ensure your signing keys
  are kept safe and cannot be stolen if your web server is compromised".
  For CI, `security-and-reliability/index.md:19` (2.2.2): "Please use
  the Keychain, or pass the key as standard input in CI environments
  when using `--ed-key-file -`". Public key `SUPublicEDKey` in
  `Info.plist` (`index.md:103`). Two roots: an update must pass EdDSA and
  the new bundle's code signature must match the old
  (`Sparkle/SUUpdateValidator.m:345`); one of the two may be rotated at
  a time (`index.md:129` "changes either your Apple code signing
  certificate or your EdDSA keys (but not both)"). What is signed: the
  archive always; the feed and release notes only with
  `SURequireSignedFeed` (default NO, `customization/index.md:43`;
  `index.md:117` "with a signed feed, an attacker that compromises an
  app's update server will not be able to inform and trick existing
  users to update from another location"); the source warns for package
  updates on an unsigned feed (`SUAppcastDriver.m:320` "It is strongly
  recommended to enable %@ and sign your feed"). Downgrade: offers only
  newer (`SUAppcastDriver.m:647-649`, `isItemNewer`); no expiry
  (`SUSignedFeedFailureExpirationInterval`, 20 days, is a fallback for
  lost keys, `customization/index.md:45`).
- **TUF.** Roles root, targets, snapshot, timestamp; `tuf-spec.md:302-304`
  "The root role's private keys MUST be kept very secure and thus should
  be kept offline"; thresholds (`:292`); `:193-197` "An attacker, who is
  able to compromise a single key or less than a given threshold of
  keys, cannot compromise clients." The timestamp key is online
  (`:351`). Signs metadata (versions, hashes, lengths of targets).
  Threats (`:155-201`) include indefinite freeze (`:178-180`) and
  rollback (`:189-191` "cannot trick clients into installing software
  that is older than that which the client previously knew to be
  available"); client checks for rollback `:1346, :1400, :1465` and for
  freeze by expiry `:1363, :1417, :1474, :1521`.
- **Mullvad** (`mullvad-update/threat-model.md`). `:22-24` access
  "granted to select individuals"; `:77` "Only allow trusted people to
  publish metadata via secured Qubes machines". Metadata carries
  installer checksums and sizes (`:69-73`). `:64` "Attach an expiry date
  to the signed part of the metadata"; `:66-67` "always increasing
  counter ... don't use any metadata with a lower counter than the
  highest previously observed"; `:75` a maximum metadata size.
- **Signal Desktop.** Public key in `config/default.json:12`
  (`updatesPublicKey`), read at `ts/updater/common.main.ts:325-326`;
  where the private key lives is not in the repository. The payload's
  hash is bound to the version: `ts/updater/signature.node.ts:40`
  `` `${Buffer.from(hash).toString('hex')}-${version}` `` (SHA-256,
  `:65`), verified after download (`common.main.ts:458-470`); the yml
  manifest is unsigned. Newer only: `common.main.ts:541` `if
  (this.version && !gt(newVersion, this.version))`, `:666-667`. No
  expiry.
- **Firefox.** MAR signature (`MOZ_VERIFY_MAR_SIGNATURE`,
  `updater.cpp:3354` onwards); the signing service is not in the source.
  The MAR is signed with its product-information block (channel and
  version); downgrade is refused inside the signed package:
  `toolkit/mozapps/update/updater/archivereader.cpp:115-117`
  "VERSION_DOWNGRADE_ERROR if the application version for this updater
  is newer than the one in the MAR"; `:162-165`; the channel must match
  `ACCEPTED_MAR_CHANNEL_IDS` (`:133-148`).
- **Chromium and Omaha (CUP-ECDSA).** The response is signed over the
  request's and the response's hashes (`doc/ClientUpdateProtocolEcdsa.md:53-59`);
  the payload's `hash_sha256` (Chromium `docs/updater/protocol_3_1.md:138,
  :728`). Freshness by a client nonce: "a MITM attacker should not be
  able to replay an unmodified, authentic server response from a
  previous transaction" (`ClientUpdateProtocolEcdsa.md:13`); downgrade
  only with `rollback_allowed` (`protocol_3_1.md:364, :464`). Needs a
  signing server, which static release assets cannot be.
- **Tauri.** `updater.mdx:84` "This cannot be disabled"; `:88` public
  key in `tauri.conf.json`; `:89` "if you lose this key you will NOT be
  able to publish new updates"; `:106` the private key in the build's
  environment (`TAURI_SIGNING_PRIVATE_KEY`, `:111-113`). minisign over
  the artifact (`plugins/updater/src/updater.rs:1893-1907`, with legacy
  signatures allowed); the version bound by the trusted comment
  (`:1924` "is what stops a tampered response from pairing a new
  version number with an older release"). `updater.mdx:740` "By default
  Tauri checks if the update version is greater than the current app
  version"; downgrade only through `version_comparator` (`:741`). No
  expiry.
- **OBS Studio (macOS).** The Sparkle private key is a GitHub Actions
  secret: `.github/workflows/publish.yaml:311` `sparklePrivateKey: ${{
  secrets.SPARKLE_PRIVATE_KEY }}`, on the `release:` event (`:3-5`),
  written to a file in `.github/actions/sparkle-appcast/action.yaml:174`.
- **Homebrew.** `docs/Cask-Cookbook.md:225` `auto_updates`: "Asserts
  that the cask artifacts auto-update."

Where they disagree. Key custody: keychain, offline or named people
(Sparkle's advice, TUF's root, Mullvad) against a CI secret (Tauri's
guide, OBS). What is signed: metadata carrying hashes (TUF, Mullvad,
Omaha, Sparkle's opt-in signed feed) against the payload with the
version bound inside it (Signal, Tauri, Firefox). Freshness: only TUF and
Mullvad (expiry, counter) and Omaha (nonce); Sparkle, Signal, Tauri and
Firefox only refuse an older version. Two independent roots required
together: Sparkle alone (with its OR for rotation, D2).

### B2. Defaults, and what is sent

- **Sparkle** asks on the second launch: `customization/index.md:24`
  "By default when this is not set, automatic checking for updates is
  initially disabled but users will be prompted for permission";
  `SPUUpdater.m:442-443` "We wait until the second launch"; `index.md:177`
  "in order to make your users' first-launch impression cleaner".
  `SUAutomaticallyUpdate` defaults to NO (`customization/index.md:26`).
  Interval 86400 s, minimum one hour (`:25`).
- **KeePassXC** asks on first start: `src/gui/MainWindow.cpp:1083-1089`
  "Would you like KeePassXC to check for updates on startup?"; the next
  check after seven days (`src/networking/UpdateChecker.cpp:106-107`);
  check and tell only.
- **OBS Studio** on by default: `frontend/OBSApp.cpp:329`
  `config_set_default_bool(appConfig, "General", "EnableAutoUpdates",
  true)`.
- **Signal** on in production (`config/production.json:20`
  `"updatesEnabled": true`); polls every 30 minutes with a random offset
  (`common.main.ts:68`, `:336-338`).
- **Firefox**: `app.update.auto` true outside Windows
  (`browser/app/profile/firefox.js:156`), staging on (`:161`), interval
  six hours (`branding/official/pref/firefox-branding.js:11`); the
  request URL carries product, version, build, target, locale, channel,
  system version (`build/application.ini.in:55`).
- **Chromium updater**: base period 4.5 h, a 10 % chance of 120 %, and a
  random delay up to a minute (`docs/updater/functional_spec.md:1406-1424`).

Where they disagree: privacy-minded tools ask first (Sparkle's default,
KeePassXC); products default on (OBS, Signal, Firefox, Chrome).

### B3. When to install

- **Sparkle**: silent mode installs when the app quits;
  `customization/index.md:26` "If the application hasn't quit for
  `SUScheduledImpatientCheckInterval` the user will be presented with
  installing the downloaded update"; "Updates may be downloaded but not
  installed automatically if authorization is required". For background
  apps, `gentle-reminders/index.md:22`: installed "after the app
  terminates".
- **Firefox (macOS)**: `firefox.js:208-214`
  `app.update.noWindowAutoRestart.enabled` true: "Firefox will
  automatically restart if it is left running with no browser windows
  open", after 300000 ms.
- **Signal**: `ts/updater/macos.main.ts:48-49` "At this point, closing
  the app will cause the update to be installed automatically".
- **Tauri**: `updater.mdx:576-577` "restarting your app immediately
  after installing an update is not required".
- **System extensions (Apple)**: "Request activation of any system
  extensions as early as possible in your app's launch. Doing so helps
  the system seamlessly update the extension when updating the app."
  Replacing the app does not replace the extension; the next activation
  request does.
- **OBS virtual camera**: Sparkle swaps the app; the extension is
  replaced when the virtual-camera output is next created
  (`plugins/mac-virtualcam/src/obs-plugin/plugin-main.mm:254-264`),
  the delegate always answering replace (`:67-76`).
- Not verified: Chrome's install on next launch at source.

### B4. GitHub's own controls (`github/docs@6c6156e23d1f`)

- Required reviewers on an environment
  (`content/actions/reference/workflows-and-actions/deployments-and-environments.md:26`,
  `:28` "users who initiate a deployment cannot approve"): impossible
  with one maintainer. `:103` secrets wait for approval; `:41` a wait
  timer up to 30 days.
- Tag rulesets (`available-rules-for-rulesets.md:27` "Restrict
  creations"): do not stop whoever holds the bypassing account.
- Immutable releases
  (`content/code-security/concepts/supply-chain-security/immutable-releases.md:14,
  22-23, 25`): assets and tag locked after publication; a new release
  is not stopped.
- Artifact attestations
  (`content/actions/concepts/security/artifact-attestations.md:34`
  "Generating attestations alone doesn't provide any security benefit,
  the attestations must be verified"; `:50`).
- Net: none protects against the owner's account; only a key held
  outside GitHub does.

## Part D. Install mechanics

### D1. The update file on macOS

| Project | Downloads | Unpacks with |
| --- | --- | --- |
| Sparkle | `.dmg`, `.zip`, `.tar.*`, `.aar` (`publishing/index.md:12`) | zip: `/usr/bin/ditto -x -k` (`Autoupdate/SUPipedUnarchiver.m:33`); tar (`:26-41`); aar: `/usr/bin/aa extract` (`:44`); dmg: `hdiutil` (`Autoupdate/SUDiskImageUnarchiver.m:140`) |
| Squirrel.Mac, Electron `autoUpdater` | zip only (Electron `auto-updater.md:30-31`) | `/usr/bin/ditto -xk` (`Squirrel/SQRLZipArchiver.m:56, :121`) |
| electron-updater | the zip of `latest-mac.yml` (`packages/electron-updater/src/MacUpdater.ts:94`), served to Squirrel.Mac locally (`:149`) | Squirrel's `ditto` |
| Signal | zip (`ts/updater/common.main.ts:1153`), given to Squirrel as a `file://` feed (`ts/updater/macos.main.ts:134`) | Squirrel's `ditto` |
| Firefox | MAR (`archivereader.cpp:57` `mar_verify_signatures`) | its own updater |
| Tauri | `.app.tar.gz` and `.sig` (`updater.mdx:148-152`) | Rust `flate2` and `tar` in-process (`plugins/updater/src/updater.rs:1516-1517`) |
| Stats | dmg | `hdiutil attach -readonly` (`Kit/plugins/Updater.swift:203-209`), then `ditto` (`Kit/scripts/updater.sh:41`) |

Sparkle's documentation: "Make sure symlinks are preserved ... their code
signature will be broken if your archival tool follows symlinks"
(`publishing/index.md:14`); zip with `ditto -c -k --sequesterRsrc
--keepParent` (`:18-21`); tar only without extended attributes
(`:24-30`). Apple's notarisation page makes the zip with `/usr/bin/ditto
-c -k --keepParent` and says "you can't staple to it directly. Instead,
run `stapler` against each item that you added to the archive. Then
create a new ZIP file containing the stapled items for distribution."

Where they disagree: Sparkle, Squirrel and Electron use Apple's `ditto`;
Tauri unpacks a tarball with a Rust crate.

### D2. Checking the new bundle's code signature

- **Sparkle**: takes the installed app's designated requirement
  (`Autoupdate/SUCodeSigningVerifier.m:48`) and checks the new bundle
  against it (`SecStaticCodeCheckValidityWithErrors(...,
  kSecCSCheckAllArchitectures, requirement, ...)`, `:77`). Policy
  (`Sparkle/SUUpdateValidator.m:333-374`): EdDSA with the old key OR the
  requirement match; "Either DSA must be valid, or Apple Code Signing
  must be valid" (`:371`), the OR existing for rotation. No deep
  verification by default: "there are several reasons to stay away from
  deep verification and to prefer EdDSA signing the download archive
  instead" (`SUCodeSigningVerifier.m:74-76`). Sparkle checks the
  archive with the developer's key before unpacking.
- **Squirrel.Mac** (and Electron, electron-updater, Signal): the running
  app's designated requirement (`Squirrel/SQRLCodeSignature.m:50, :80`)
  checked with `kSecCSCheckNestedCode | kSecCSStrictValidate |
  kSecCSCheckAllArchitectures` (`:127`); no archive signature of its
  own.
- **Tauri**: the archive's minisign signature only
  (`plugins/updater/src/updater.rs:902, :1893`); no code-signature check
  (no hits for `codesign|SecStatic|gatekeeper|quarantine` in `src/`).
- **Stats**: validity only, any signer
  (`Kit/plugins/Updater.swift:298-299`, a `nil` requirement).
- Every project that checks uses the Security framework in-process; none
  spawns `codesign`.
- Quarantine: Sparkle removes it (`Autoupdate/SUPlainInstaller.m:48-50`)
  and runs `gktool scan` only to pre-warm the launch (`:95-108`);
  Squirrel clears it (`SQRLInstaller.m:257`).
- WWDC22 session 10096: "In macOS Ventura, Gatekeeper will now check the
  integrity of all notarized apps, not just quarantined apps." That is a
  validity check, not a check of the developer.
- Not read: Apple's forum threads on quarantine (the pages answered HTTP
  429).

Where they disagree: Sparkle (archive signature OR requirement, always
validity), Squirrel (requirement only), Tauri (archive signature only),
Stats (validity only).

### D3. The swap

- **Sparkle**: the new app into a directory on the destination volume
  (`NSItemReplacementDirectory`, `Sparkle/SUFileManager.m:668`;
  `SUPlainInstaller.m:182-205`); first an atomic `renamex_np(...,
  RENAME_SWAP)` (`SUPlainInstaller.m:235-244`); otherwise the old app
  aside (`:255-279`), the new one in (`:298`), and on failure "Attempt
  to restore our old app back the way it was" (`:310`); the old bundle
  removed at cleanup (`:401-405`).
- **Squirrel.Mac**: ShipIt moves the target aside
  (`SQRLInstaller.m:272-290`), refuses while instances run (`:364-374`),
  installs (`:381`), restores on error (`SQRLInstaller.h:66-67`); at
  most three attempts (`ShipIt-main.m:47, :136-143`).
- **Tauri** (in the running app, no helper): refuses when the temporary
  directory is on another volume (`updater.rs:1493-1506`);
  `renamex_np(... RENAME_SWAP)` (`:1646`), otherwise two renames with a
  restore (`:1658-1662`); `PreviousAppNotRestored` when the restore
  fails (`:1565-1570`); then the app restarts (`updater.mdx:364-381`).
- **Firefox** (a separate updater after exit): "1. Move destDir to
  tmpDir ... 2. Move newDir to destDir. In case of failure, revert step
  1 and abort. 3. Delete tmpDir" (`updater.cpp:3199-3202`).
- **Stats**: a script waits for the old process
  (`Kit/scripts/updater.sh:74-75`), moves old aside and new in
  (`:49-55`), opens the new app (`:79-81`).
- Why a helper: Sparkle's installer runs as a launchd agent or daemon
  and waits for the app to end (`Documentation/Installation.md:8, :82,
  :115`); Squirrel's "is meant to be used only after the app that will
  be updated has terminated" (`SQRLInstaller.h:48-49`).
- Not found: an Apple document on renaming a running app's bundle (Apple
  documentation not searched for it; no web search run).

### D4. App Management and `NSUpdateSecurityPolicy`

- WWDC22 session 10096: "Apps validly signed by the same developer
  account or team will continue to be able to update each other. This
  will just work."
- Apple's `NSUpdateSecurityPolicy`: "For signed apps, macOS allows apps
  from the same developer — those sharing the same Team ID — to modify
  the app's bundle."
- Sparkle skips the atomic swap when its installer's team differs from
  the update's or the update has a custom policy
  (`SUPlainInstaller.m:349-359`). Sparkle issue
  [#2591](https://github.com/sparkle-project/Sparkle/issues/2591)
  (2024-06-25): "For the vast majority it should be fine to not add a
  custom update security policy. Sparkle does not encourage it."
  (comment of 2024-06-29).
- A user report: warpdotdev/warp issue #12576 (2026-06-12), the App
  Management request attributed to self-update, not confirmed by the
  vendor.
- Not found: whether the swap or the move aside matters when the teams
  match.

### D5. `/Applications` not writable

- **Sparkle** decides by writability
  (`InstallerLauncher/SUInstallerLauncher.m:340-374`) and in automatic
  mode does not prompt: "try sometime later when interaction is allowed"
  (`:469-471`); `customization/index.md:26` "Updates may be downloaded
  but not installed automatically if authorization is required".
- **Squirrel.Mac** (`SQRLUpdater.m:417-424`), **Tauri**
  (`updater.rs:1580-1590`) and **Stats**
  (`Kit/plugins/Updater.swift:185`) prompt for an administrator's
  password.

### D6. When, for a background or menu-bar app; idle thresholds

- **Sparkle**: "In either case Sparkle will always attempt to install
  the update when the app terminates" (`Sparkle/SPUUpdaterDelegate.h:434`);
  a delegate may install earlier with `immediateInstallHandler`
  (`:430-432`). Not quit within `SUScheduledImpatientCheckInterval`
  (one week, `SPUUpdaterSettings.m:418-428`), the user is shown the
  update.
- **Firefox (macOS)**: `app.update.noWindowAutoRestart.delayMs = 300000`
  (`browser/app/profile/firefox.js:211-214`); "If it is left in this
  state for a while and an update is pending, we should restart Firefox
  on our own" (`UpdateService.sys.mjs:7454-7457`); not when the state is
  not pending, elevation is needed or a window reopened (`:7667-7695`).
- **Menu-bar apps**: Rectangle sets `SUScheduledCheckInterval` 172800 s
  (`Rectangle/Info.plist:48-49`) and only `automaticallyChecksForUpdates`
  (`AppDelegate.swift:138`); MonitorControl sets
  `SUEnableAutomaticChecks` (`MonitorControl/Support/AppDelegate.swift:133`);
  Maccy exposes only the check toggle
  (`Settings/GeneralSettingsPane.swift:26`). None sets
  `SUAutomaticallyUpdate` or `automaticallyDownloadsUpdates`, so none
  installs or relaunches by itself. Stats defaults to `silent`
  (`Stats/helpers.swift:78`), which downloads and installs at once
  (`Stats/helpers.swift:191-200`).

**Idle thresholds before an install (searched 2026-12-11).**

- Sparkle at `ab7d71291238`: searched `.m`, `.h` and `.swift` files for
  `idle`, `systemUptime`, `SecondsSinceLastEvent`, `CGEventSource`,
  `isActive`, `NSProcessInfo`, `SUScheduledImpatientCheckInterval` and
  `ImpatientUpdateCheck`. Found one idle rule, and it is not for
  installing: `standardUIScheduledUpdateIdleEventLeewayInterval`
  returns five minutes (`Sparkle/SPUUpdaterSettings.m:431-442`, "// 5
  minutes"; "The amount of time the app is allowed to be idle for us to
  consider showing an update prompt right away when the app is active",
  `Sparkle/SPUUpdaterSettings+Debug.h:27`). The standard user driver
  shows a scheduled update's alert at once when the app is active and
  `CGEventSourceSecondsSinceLastEventType` reports five minutes without
  input and the app holds no display-sleep assertion
  (`Sparkle/SPUStandardUserDriver.m:213-260`), and "this is not done for
  background running applications" (`:217`). `NSProcessInfo` appears
  only to hold off automatic termination during a download or an
  install connection (`Downloader/SPUDownloader.m:111-140`,
  `InstallerConnection/SUInstallerConnection.m:41-50`). No idle
  condition before an automatic install: those wait for quit, or for
  the impatient interval, which shows the update instead of installing
  it.
- Stats, Rectangle, MonitorControl, Maccy at the pins above: searched
  `.swift`, `.m`, `.h`, `.plist` and `.sh` files for `idle`,
  `SecondsSinceLastEvent`, `CGEventSource`, `systemUptime`,
  `IOPMAssertion`, `HIDIdleTime`, `NSBackgroundActivityScheduler`,
  `automaticallyDownloadsUpdates`, `SUAutomaticallyUpdate`,
  `willInstallUpdateOnQuit` and `immediateInstall`. None has an idle
  threshold before installing or relaunching. Stats has an input-idle
  test (`UserContext.secondsSinceLastInput`, `Kit/helpers.swift:2397-2400`)
  but uses it only to delay its support window
  (`Stats/helpers.swift:292` "the support window is delayed: no recent
  user activity"), not its update, which installs at once
  (`Stats/helpers.swift:191-200`). The other hits are unrelated
  (Rectangle's animation clocks, Maccy's paste event source,
  MonitorControl's shortcut field).
- Result: Firefox's 300 s with no window is the one precedent for an
  idle time before an unattended install. Sparkle's five minutes decide
  only when an alert may take focus.

### D7. Metered and Low Data Mode

- Chromium: "Linux and macOS don't have mechanisms to detect if a
  connection is metered." (`chrome/updater/update_block_check.cc:17`);
  on Windows background updates on metered networks are allowed anyway
  (`update_block_check_win.cc:21-26`).
- Sparkle: the default session configuration
  (`Downloader/SPUDownloader.m:84`), no use of
  `allowsExpensiveNetworkAccess`, `allowsConstrainedNetworkAccess` or
  `NWPath`.
- Tauri: no `expensive|constrained|metered` in `src/`. Firefox: a code
  search for `metered` found nothing in `toolkit/mozapps/update`.
  Signal: nothing.
- Apple: `NWPath.isConstrained` "Whether the path uses an interface in
  Low Data Mode"; `isExpensive` "considered expensive, such as Cellular
  or a Personal Hotspot"; `allowsConstrainedNetworkAccess`: "put off
  discretionary tasks until a nonconstrained interface becomes
  available."
- Result: no surveyed updater defers on macOS; Apple's guidance says a
  discretionary download should.

### D8. Failures of automatic updates

- Sparkle: the silent driver shows an error only if an update had been
  shown (`Sparkle/SPUScheduledUpdateDriver.m:106`).
- Firefox: `app.update.backgroundMaxErrors = 10` "background check
  failures to allow before notifying the user" (`firefox.js:120-123`);
  two download attempts (`:125-127`).
- Signal: one automatic retry after a day (`common.main.ts:131-133,
  :423-428`), then a "Cannot update" dialog (`:286-307`).
- Squirrel ShipIt: aborts and restores after three attempts, logging
  only (`ShipIt-main.m:47, :136-143`).
- Stats: an alert on any install error (`Stats/helpers.swift:196`).

### D9. Start delay and scheduling

- Sparkle: checks at once when overdue ("We're overdue! Run one now.",
  `SPUUpdater.m:552-589`); one day by default
  (`SPUUpdaterSettings.m:413`); the timer counts sleep ("if the computer
  sleeps we want to include that time spent in our timer",
  `SPUUpdaterTimer.m:35-37`) and is one-shot (`:38`), so a long sleep
  gives one check on wake.
- Firefox: `app.update.timerFirstInterval = 30000` ms
  (`firefox.js:103-105`); six hours.
- Chromium: an initial delay of up to one second
  (`chrome/updater/configurator.cc:107`, `constants.h:662`); 4 h 30 min
  (`:326-327`); a factor 1.0 to 1.2 with probability 0.1 (`:339-349`).
- Signal: a 30-minute grid plus a random offset
  (`common.main.ts:68, :333-341`).
- Stats: `NSBackgroundActivityScheduler` (`Stats/helpers.swift:132-145`).

### D10. Several users on one Mac

- Sparkle: "This does not include running instances from other logged
  in sessions -- that may require authenticating all the time, so trade
  off is not worthwhile" (`Documentation/Installation.md:133`).
- Squirrel.Mac lists only the current user's instances
  (`SQRLInstaller.m:364-366`). Tauri: no check. Firefox: not checked.
- No updater found that sees an instance in another user's session.

## Not verified

Chrome's install on next launch at source; where Signal and Firefox keep
their private keys; Homebrew's `brew upgrade --greedy` text; Sparkle
replacing an app whose system extension is active; an Apple statement on
renaming a running app's bundle; Apple's forum threads on quarantine;
Firefox's handling of several users; whether Network.framework's path
monitor is reachable from Garim without new dependencies.
