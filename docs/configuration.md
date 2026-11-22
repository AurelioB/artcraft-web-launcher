# Configuration reference

ArtCraft Web Launcher (the `craft-host` binary) combines its compiled-in [app manifest](../host/src/manifest.toml), an optional operator `config.toml`, and process environment variables. Copy the [annotated example](../config.example.toml) to `CONFIG_DIR/config.toml` to start; it contains the default settings and examples of optional sections. The file is read when the process starts: restart the server after changing it. Commands invoked separately read it again. A missing file uses built-in defaults; an unreadable or invalid file is an error. Unknown TOML keys are rejected, including unknown keys in app tables; built-in apps also reject changes to their definitions.

`CRAFT_CONFIG` selects the config file (default `/config/config.toml`). `CONFIG_DIR` in this document means **the directory containing that file**, not an independently read environment variable; relative GitHub token and OIDC secret paths resolve there. In the supplied Compose setup, the host-side `.env` variable `CONFIG_DIR` is mounted read-only at `/config`. The other `.env` path variables are host-side mount sources, not process settings. Use separate absolute container paths for config, data, state, cache and work (and logs, if enabled); `LOG_DIR` may instead be a child of `STATE_DIR`. Other overlapping paths are rejected.

**Values and units:** A size takes a nonnegative integer number of bytes or a quoted nonnegative number with an optional case-insensitive unit: `B`, `KB`, `MB`, `GB`, `TB` (powers of 1000) or `KiB`, `MiB`, `GiB`, `TiB` (powers of 1024). Without a unit, a string is bytes. A duration takes a nonnegative integer number of seconds or a quoted nonnegative number with optional *lowercase* `s`, `m`, `h` or `d` (seconds, minutes, hours, days); without a unit, a string is seconds. Boolean settings use TOML `true`/`false`; lists use TOML arrays. Where no minimum is listed, zero is accepted. Integer fields marked `u32`/`u64` must fit the corresponding unsigned type; sizes/durations use the parser's saturating arithmetic on overflow.

## `[server]`

| Key | Type; default | Meaning and validation |
| --- | --- | --- |
| `listen` | string; `"0.0.0.0:8080"` | TCP socket address (`IP:port`; bracket IPv6 literals), on the container's network. Compose publishes container port 8080. |
| `trusted_proxies` | string list; `[]` | IPv4/IPv6 addresses or CIDR networks whose forwarding and proxy-auth headers are trusted. Bare addresses match one host; CIDR prefixes must fit the address family. Only trusted peers' `X-Forwarded-Proto` (HTTPS/Secure-cookie detection), `X-Forwarded-Host` and configured identity headers are honored. Required nonempty for proxy sign-in. Set this to the actual proxy network, not arbitrary clients. |

## `[cloud]`

| Key | Type; default | Meaning and validation |
| --- | --- | --- |
| `enabled` | bool; `false` | Enables the complete server document feature: storage API, floating panel and native editor bridge. Requires a sign-in method and `[auth] apps = "signed-in"`. Restart to apply. False does not initialize document storage or inject the client. |
| `max_file` | size; `"1GiB"` | Positive maximum document size, no greater than quota or 1TiB. Chunks are 4MiB. |
| `quota` | size; `"10GiB"` | Positive global data budget across all accounts, versions, pending upload reservations and orphan files; at most 1PiB. SQLite metadata is not included. |

There is no end-user cloud switch. Disabling the feature preserves existing documents and local
editor data. The [bridge contract and limitations](cloud-storage.md) describe compatible apps,
user isolation, backups and changing accounts on a shared browser.

## `[updater]`

| Key | Type; default | Meaning and validation |
| --- | --- | --- |
| `check_on_startup` | bool; `true` | Continue the persisted check schedule: apps never checked or already due are checked promptly. `false` waits a full interval after startup. |
| `check_interval` | duration; `"1h"` (3600s) | Interval for scheduled checks; at least 60s. Without `github_token_file` it is stretched, if needed, to 2 minutes per enabled app, so scheduled checks need at most 30 of the 60 API requests per hour GitHub allows an IP address without a token (45 apps: every 90 minutes). |
| `http_timeout` | duration; `"30s"` | GitHub API request timeout (also used by doctor/OIDC connectivity); greater than zero. |
| `download_timeout` | duration; `"15m"` | Archive-download request timeout; greater than zero. |
| `max_retries` | u32; `3` | Additional attempts for retryable network requests; at most 10. |
| `retry_backoff` | duration; `"5s"` | Initial retry delay. |
| `retry_backoff_max` | duration; `"5m"` | Maximum retry delay. |
| `github_api_url` | string; `"https://api.github.com"` | Base URL of GitHub-compatible API; must start with `http://` or `https://`. |
| `github_token_file` | string; `""` | Optional readable token file for GitHub API authentication. Empty disables it; relative paths resolve against `CONFIG_DIR`, absolute paths are accepted. The token is not logged. Without a token, scheduled checks also stop for the rest of GitHub's rate-limit window once it reports 10 or fewer requests left (shared by every unauthenticated client on the IP address), leaving them for manual checks; with one they run until the quota is used up. Either way, a scheduled check that GitHub refuses for the rate limit waits for the reset instead of reporting an error. |
| `activation` | string; `"immediate"` | `"immediate"` makes new installations active for new visitors at once; `"idle"` waits for the app to receive no requests for `idle_after`. Existing tabs retain their release URLs, but idle detection cannot see activity that generates no requests. Per-app override available. |
| `idle_after` | duration; `"30m"` | Quiet period for idle activation; per-app override available. |
| `heartbeat_interval` | duration; `"30s"` | Interval for updater heartbeat writes; greater than zero. |
| `lock_wait` | duration; `"10m"` | Time operations wait for the shared updater lock. |
| `log_max_size` | size; `"10MiB"` | Rotate `LOG_DIR/updater.log` after a logged line takes it over this size; used only when file logging is enabled. |
| `log_backups` | u32; `5` | Rotated log files to keep (`updater.log.1`, etc.); `0` discards the old file on rotation. |

## `[limits]`

| Key | Type; default | Meaning and validation |
| --- | --- | --- |
| `max_download` | size; `"512MiB"` | Maximum download archive size. |
| `max_extracted` | size; `"1GiB"` | Maximum total extracted size of an archive. |
| `max_files` | u64; `5000` | Maximum extracted file count; greater than zero. |
| `max_compression_ratio` | u64; `200` | Maximum archive compression ratio; greater than zero. |
| `min_free_space` | size; `"256MiB"` | Minimum free space reserved when downloading to `WORK_DIR`, caching in `CACHE_DIR`, and promoting to `DATA_DIR`. |

## `[retention]`

| Key | Type; default | Meaning and validation |
| --- | --- | --- |
| `keep_latest` | u32; `1` | Installed releases kept per app, **counting the active release first**; at least 1. Set 2 or more to normally retain an older release for rollback. Per-app override available (there is no additional per-app minimum check). Pending and pinned releases are also retained. |
| `keep_days` | u32; `0` | Also retain releases installed within this many days; `0` disables the age rule. Per-app override available. |
| `keep_recently_used` | duration; `"0"` (0s) | Also retain replaced releases that served requests recently so existing tabs can fetch release-specific files; `0` disables the grace period. Request activity is in memory, so it does not survive restart. |
| `cache_max_size` | size; `"2GiB"` | Maximum total size of downloaded archives; prune least-recently-used archives. Does not include the API response cache. |

## `[auth]`

Accounts and roles (`user`, `admin`) live in `STATE_DIR/users.sqlite3` and are managed through `/admin` or `craft-host user …`. Configure sign-in independently of app access. Administrators can also use apps.

| Key | Type; default | Meaning and validation |
| --- | --- | --- |
| `methods` | string list; `[]` | Allowed entries: `"local"` (password form), `"oidc"` (OpenID Connect), `"basic"` (HTTP Basic against the account database), `"proxy"` (trusted proxy identity). Empty means no sign-in: anyone reaching enabled `/admin` is an administrator; only use behind external protection. `local` and `oidc` can be combined; `basic` and `proxy` each must stand alone. OIDC needs `[auth.oidc]`; proxy needs `[server] trusted_proxies`. |
| `apps` | string; `"public"` | `"public"`: anyone who reaches the server can access launcher and apps. `"signed-in"`: only signed-in users/admins; requires a nonempty sign-in method. |
| `session_ttl` | duration; `"12h"` | Interactive sign-in session lifetime; at least `"1m"`. |
| `cookie_secure` | string; `"auto"` | `"auto"` sets Secure when the client used HTTPS (including trusted `X-Forwarded-Proto`), `"always"` always sets it, `"never"` never sets it. |
| `admin_users` | string list; `[]` | OIDC/proxy user names granted admin. With proxy sign-in and enabled admin, this list or `admin_groups` must be nonempty. |
| `admin_groups` | string list; `[]` | OIDC/proxy groups granted admin. With proxy sign-in and enabled admin, this list or `admin_users` must be nonempty. |
| `user_groups` | string list; `[]` | OIDC/proxy groups granted user access; empty admits other authenticated identities as users. Admin matches take precedence. If this list is nonempty, identities matching neither an admin list nor a user group have no access. |

For OIDC, setting **any** of the three role lists makes provider claims decide roles at every sign-in; with all three empty, account roles are managed locally and new OIDC accounts receive the user role. For proxy authentication, the proxy supplies identity and groups; secure the proxy and do not expose a path around it.

### `[auth.oidc]`

Only required if `"oidc"` is in `methods`. The section's options have the defaults below; `issuer`, `client_id` and `redirect_url` must be supplied for working OIDC sign-in.

| Key | Type; default | Meaning and validation |
| --- | --- | --- |
| `name` | string; `"single sign-on"` | Label on the sign-in button. |
| `issuer` | string; `""` | OIDC issuer URL; trimmed of trailing `/`; must start with `http://` or `https://` when OIDC is enabled. |
| `client_id` | string; `""` | OIDC client identifier; nonempty when OIDC is enabled. |
| `client_secret_file` | string; `"oidc-client-secret"` | Secret file path relative to `CONFIG_DIR`, or absolute. A missing file enables a public PKCE client; protect a present secret file from other users. |
| `redirect_url` | string; `""` | Public callback URL; must start with `http://` or `https://` and end in `/auth/oidc/callback` when OIDC is enabled. |
| `scopes` | string list; `["openid", "profile", "email"]` | Requested OIDC scopes; must include `"openid"` when OIDC is enabled. |
| `username_claim` | string; `"preferred_username"` | Provider claim used as the account name. |
| `groups_claim` | string; `"groups"` | Provider claim used for group-based role rules. |
| `create_users` | bool; `true` | Create a local account for a previously unknown OIDC identity on first sign-in. |
| `link_by_email` | bool; `false` | Link unknown identities to existing accounts with the same email only when the provider reports that email verified. Enable only if the provider does not reassign email addresses. |

OIDC sign-in cannot be combined with `[admin] host`: its single callback host cannot establish a session on the separate admin host.

### `[auth.proxy]`

Used with `methods = ["proxy"]`. Header names must be nonempty and contain only ASCII letters, digits, `-` or `_`. Both are accepted **only** from trusted proxy peers.

| Key | Type; default | Meaning and validation |
| --- | --- | --- |
| `user_header` | string; `"Remote-User"` | Header containing the signed-in user name. |
| `groups_header` | string; `"Remote-Groups"` | Header containing groups (comma- or `|`-separated). |

## `[admin]`

| Key | Type; default | Meaning and validation |
| --- | --- | --- |
| `enabled` | bool; `false` | Serve the administration interface at `/admin/` on the apps' listener. With no sign-in configured, anyone who can reach it is an administrator. |
| `host` | string; `""` (unset) | Restrict `/admin` to this host name (optional `:port`); apps are not served on that host. Whitespace is trimmed and the host is lowercased. Nonempty values require nonempty dot-separated ASCII alphanumeric/`-` labels and, if specified, a nonzero numeric port fitting `u16`. No URL scheme/path or IPv6 literal. Incompatible with OIDC sign-in. Without a separate host, admin and apps share a browser origin. |

## `[launcher]`

| Key | Type; default | Meaning and validation |
| --- | --- | --- |
| `screenshots_url` | string; the pinned tag of `storytold/craft-launcher-assets` (`https://raw.githubusercontent.com/storytold/craft-launcher-assets/v1`) | Where the server fetches the screenshots shown on the launcher's app pages: `<url>/<app>/<key>.jpg`, only for pictures named in the vendored catalogue and only for enabled apps. Each picture is fetched once (JPEG only, at most 2 MiB, `[updater] http_timeout`) and kept in `CACHE_DIR/shots`; browsers never contact the source. A failed picture is not requested again for 10 minutes. With `[auth] apps = "signed-in"`, screenshots need a signed-in account like the apps (the launcher's other static files do not). Must be an `http(s)` URL; `""` turns screenshots off. |

## `[discovery]`

New apps are found at run time, so a Craft app released after this version of `craft-host` appears without an upgrade or a config change. Once per `interval` (daily by default), the server reads two sources: the ArtCraft release feed (the service ArtCraft Launcher reads) and the ArtCraft site's app list at `metadata_url`. The time of the last successful read is kept, so restarts cost no request; a read that fails for both sources is tried again an hour later (or at the next start), and one source failing does not stop the other.

- A **feed** entry becomes an app when its repository is a GitHub `owner/name`, under ArtCraft's `storytold` account or a community publisher's, and its latest release has a `<id>-web-<version>.zip` web archive; the launcher itself, desktop-only apps and malformed entries are ignored. As of November 2026 the feed still lists only the first twelve apps and the launcher.
- An app the **site's list** links to as `<metadata_url>/<id>` (on the site's own origin) becomes an app when its repository `storytold/<id>` has a stable (not pre-release) release among its recent ones with a `<id>-web-<version>.zip`. Each read costs one GitHub API request per listed app that is not already known; an app with no web release yet is looked at again at the next read. The launcher's own page, links elsewhere and IDs that are not valid app IDs are ignored.

A discovered app installs from the repository it was first found with (neither source can move it to another repository later), with the suite's conventions (artifact pattern `<id>-web-{version}.zip`, `SHA256SUMS.txt`, entry and release directory named after the ID) and through the normal update path: release lists from the GitHub API, checksums, archive limits and validation. It is enabled like the built-in apps; an administrator can disable it in `/admin`. An app found this way that is in the vendored ArtCraft Launcher catalogue (TextureCraft, MaterialCraft) also takes its name, tagline, brand colors and suite order from there.

Its launcher presentation comes from the app's page on the ArtCraft site, `<metadata_url>/<id>`: the schema.org `SoftwareApplication` data describing that app (its `sameAs` is the GitHub repository or its `url` the page) gives the name, description, logo (`thumbnailUrl`, else the site's `/images/apps/<id>/icon.webp`) and screenshots; the page's `og:title` and `og:description` give the app page's headline and the one-line tagline (for apps outside the catalogue). Only URLs on the site's own origin are used, also across redirects, and every download is bounded (feed 4 MiB, app list and page 2 MiB, logo 512 KiB as WebP, PNG or JPEG, at most 12 screenshots; responses may be gzipped). The logo is stored next to the record; screenshots are fetched on demand and cached like the catalogue's (see `[launcher] screenshots_url`), and both need a signed-in account when the apps do. The page carries no brand color, so discovered apps outside the catalogue have none. Each page, logo and screenshot is fetched once; a page that does not exist yet, or a logo that failed to download, is tried again at the next read. To pick up changes on the site, an administrator uses **Refresh app info** in `/admin` (see [admin](admin.md#administration-interface)): it reads both sources at once and every discovered app's page and logo again, and drops their cached screenshots.

Apps from the built-in manifest or `config.toml` always win: an entry or link with their ID is ignored, and a discovered app that `config.toml` later defines becomes that app. A discovered app whose URL path or release directory is taken by another app is logged and left out; discovery never makes the configuration invalid. A source that cannot be read is logged and adds nothing; apps found earlier stay. Discovered apps are kept in `STATE_DIR/discovered/apps.json`, so they survive restarts and outages; CLI commands (`status`, `update`, …) see them too.

| Key | Type; default | Meaning and validation |
| --- | --- | --- |
| `feed_url` | string; `"https://api.storyteller.ai/v1/craft_apps/release_info"` | The ArtCraft release feed. Must be an `http(s)` URL; `""` stops reading it (apps found earlier stay). |
| `metadata_url` | string; `"https://getartcraft.com/apps"` | The site's app list, and the base of the apps' pages, `<metadata_url>/<id>`; a trailing `/` is trimmed. Must be an `http(s)` URL; `""` stops reading the list, the pages and offering their screenshots, so apps discovered from then on show only the feed's name. With both `""`, discovery is off. |
| `interval` | duration; `"1d"` | Time between two reads of the sources; at least `"1h"`. |

## Apps and the built-in manifest

The [built-in manifest](../host/src/manifest.toml) is compiled into `craft-host`; do not edit it to customize a deployed server. It lists the apps of the ArtCraft Launcher catalogue: the official PhotoCraft, VectorCraft, FilmCraft, LightCraft, PdfCraft, EffectCraft, DesignCraft, WordCraft, DeckCraft, GridCraft, CADCraft, SoundCraft, FigCraft and Craft Anything, and the community app SolidCraft (Tangency Labs). All of them are installed and kept up to date unless an administrator disables them in `/admin` or `config.toml` sets `enabled = false`. They are auto-updated on the stable channel, use `SHA256SUMS.txt` as a checksum-asset name, and serve under `/<entry>/` (stable URL) while versioned resources live at `/<entry>/<version>/`. An app's default `entry` is its ID; its default `release_dir` is `releases/<id>` under `DATA_DIR`. An app released after this version is discovered at run time (see [`[discovery]`](#discovery)); an `[apps.<id>]` section (below) defines any other app, or one that discovery is turned off for.

Built-in apps follow the suite's conventions, so the manifest names only what differs:

- Name, tagline, brand colors, publisher (official or community, shown as the launcher's "by …" byline) and product page come from the ArtCraft Launcher catalogue vendored in [`host/assets/vendor/craft-launcher`](../host/assets/vendor/craft-launcher/README.md).
- The repository is the catalogue's (`storytold/<id>` for official apps, the publisher's own for a community app: SolidCraft is `tangency-labs/solidcraft`), and the artifact pattern is `<id>-web-{version}.zip` plus the same for every former ID: PdfCraft (repository `storytold/pdfcraft`, formerly `storytold/printcraft`) also matches `printcraft-web-{version}.zip`, its name through v0.2.1.
- LightCraft excludes the unused native-build files its web archives contain (`.fingerprint/**`, `build/**`, `deps/**`, `examples/**`, `incremental/**`, `.cargo-lock`, `.cargo-build-lock`, `.cargo-artifact-lock`).

A `[apps.<id>]` section with an existing ID overlays **only** operator settings; omitting it leaves all manifest/default values intact. Built-in apps allow exactly: `enabled`, `auto_update`, `pinned_version`, `channel`, `release_dir`, `entry`, `origin`, `activation`, `idle_after`, `keep_latest`, `keep_days`. A definition key (`name`, `repository`, `artifact_patterns`, `checksum_assets`, `exclude`, `icon`, `notes`, `category`, `tagline`, `color`) is rejected in a built-in app section even if its value equals the manifest value.

An additional `[apps.<id>]` accepts **all** keys below. It needs a `name` unless the ID is in the vendored catalogue, and otherwise defaults to the suite's conventions: `repository = "storytold/<id>"` and `artifact_patterns = ["<id>-web-{version}.zip"]`. A new Craft app is therefore just `[apps.examplecraft]` with `name = "ExampleCraft"`. IDs (and `entry`) are 1–63 ASCII bytes, start with a lowercase letter or digit, and otherwise contain only lowercase letters, digits or `-`. Entries must be unique; `admin`, `auth`, `launcher`, `healthz`, `readyz` and `status` are reserved. Release directories may not overlap, even for disabled apps.

### `[apps.<id>]` operator settings (built-in or additional)

| Key | Type; default | Meaning and validation |
| --- | --- | --- |
| `enabled` | bool; `true` | Whether the app is served and kept up to date. An administrator's choice in `/admin` takes precedence (it is stored in the app's state record while it differs from this value). A disabled app keeps its installed releases on disk. |
| `auto_update` | bool; `true` | If `false`, allow initial installation but skip later automatic upgrades; manual `update` can still install. |
| `pinned_version` | string; unset (`""` is also unset) | Pin to a semantic release version (e.g. `"0.5.0"`, optionally prefixed with `v`). Trims whitespace; a CLI/admin-set pin in persistent state takes precedence. |
| `channel` | string; `"stable"` | `"stable"` excludes prereleases; `"prerelease"` also considers prereleases. |
| `release_dir` | string; `"releases/<id>"` | App-specific relative path under `DATA_DIR`; no absolute path, backslash, parent traversal or component beginning with `.`. Each normalized component must start with an ASCII letter or digit; remaining characters may be ASCII letters, digits, `.`, `_`, `-` or space. Must not overlap another app's release directory. |
| `entry` | string; `<id>` | Unique app URL path segment (`/<entry>/`), subject to the ID syntax and reserved-entry rules above. |
| `keep_latest` | u32; `[retention] keep_latest` (`1` by default) | Override the per-app count of retained releases, active first. The global setting checks for at least 1; the per-app override does not have that validation. |
| `keep_days` | u32; `[retention] keep_days` (`0` by default) | Override per-app age-based retention in days. |
| `origin` | string; unset (`""` is also unset) | Optional separate app link origin for isolated browser storage. `http(s)://host[:port]` only, no path or IPv6 literal; host DNS-style labels (1–63 ASCII letters/digits/`-`, not beginning/ending in `-`; total host length at most 253), port 1–65535. Whitespace and trailing `/` are trimmed. The server answers on that host; DNS/TLS and routing are your responsibility. |
| `activation` | string; `[updater] activation` (`"immediate"` by default) | Override when this app's new release becomes active: `"immediate"` or `"idle"`. |
| `idle_after` | duration; `[updater] idle_after` (`"30m"` by default) | Override quiet period for this app's idle activation. |

### `[apps.<id>]` definition keys (additional apps only)

| Key | Type; default | Meaning and validation |
| --- | --- | --- |
| `name` | string; the catalogue's name, else **required** | App's displayed name; no further nonempty check. |
| `repository` | string; the catalogue's, else `"storytold/<id>"` | GitHub `owner/name`; each side must be nonempty and contain only ASCII letters, digits, `_`, `.`, `-`. |
| `artifact_patterns` | string list; `["<id>-web-{version}.zip"]` (plus former catalogue IDs) | ZIP asset file names with `{version}` **exactly once** and no `/`, ending in `.zip`; nonempty. Matched to release versions; exactly one matching asset per release is required. Multiple patterns support historical renames. |
| `checksum_assets` | string list; `["SHA256SUMS.txt"]` | Exact release-asset names sought for checksum verification. An asset's SHA-256 may also come from the GitHub API; releases without a usable digest are not installed. |
| `exclude` | string list; `[]` | Archive exclusion patterns (e.g. `"build/**"`). For patterns not starting with `*`, validation requires a relative path without parent traversal after stripping a trailing `/**`; `"*"`, `"**"`, `"**/*"` and patterns starting with `index.html` are rejected to protect the entry page. |
| `icon` | string; `""` | Optional path within a release for the launcher icon; if nonempty, must be relative without parent traversal. Without it the launcher uses the release's own favicon (the first `<link rel="icon">` in `index.html` whose `href` is a plain relative path to a file in the release), else a monogram. |
| `notes` | string; `""` | Implementation notes about the app, reported in `status.json`. |
| `category` | string; `""` | Short label, reported in `status.json`. |
| `tagline` | string; the catalogue's, else `""` | One-line launcher description. |
| `color` | string; the catalogue's, else `""` | Launcher brand color; if nonempty, `#` followed by exactly six ASCII hexadecimal digits. |

For a concrete built-in override or additional-app template, see [config.example.toml](../config.example.toml). That annotated example shows all global defaults and every built-in override key.

## Process environment

These are read directly by the binary (not from `config.toml`). For path overrides, unset or whitespace-only values select the listed default. Paths for `DATA_DIR`, `STATE_DIR`, `CACHE_DIR`, `WORK_DIR`, the config file's parent and an enabled `LOG_DIR` must be absolute and separate, except that logs may be inside state.

| Variable | Default | Meaning |
| --- | --- | --- |
| `CRAFT_CONFIG` | `/config/config.toml` | Operator config file. Its parent is `CONFIG_DIR`. |
| `CRAFT_DATA_DIR` | `/srv/data` | Published releases and staging. |
| `CRAFT_STATE_DIR` | `/srv/state` | Updater state, locks, history, heartbeat and user database. |
| `CRAFT_CACHE_DIR` | `/srv/cache` | Verified archives and GitHub API cache. |
| `CRAFT_WORK_DIR` | `/srv/work` | Temporary in-progress downloads. |
| `CRAFT_LOG_DIR` | unset | Optional file logging directory. Without it, logs go to stderr only. |
| `CRAFT_LOG_LEVEL` | `info` | `debug`, `warn`, `error` or `info`; case-insensitive, with other values (including `trace`) falling back to `info`. Only `craft_host` log targets are emitted. |
| `FILE_UMASK` | inherited process umask (Compose: `0022`) | Optional octal mask of up to four digits; invalid values or masks removing owner permissions are rejected. Applies to server-side file/directory creation. The sample `.env.example` sets `0002` instead. `doctor` also reads it. |
| `CRAFT_ALLOW_ROOT` | unset | Mutating commands refuse to run as root unless exactly `1`. `doctor` still reports root as a failure. Run as a non-root identity instead. |

**Doctor-only variables:** `RUN_UID` and `RUN_GID` are optional decimal numeric identities checked against the actual process UID/GID for diagnostic warnings (zero triggers a warning); they do **not** switch the binary's identity. Compose uses them in its `user:` setting and passes them to doctor. `CRAFT_HOST_CONFIG_DIR`, `CRAFT_HOST_DATA_DIR`, `CRAFT_HOST_STATE_DIR`, `CRAFT_HOST_CACHE_DIR`, `CRAFT_HOST_WORK_DIR`, and optionally `CRAFT_HOST_LOG_DIR` are host-side paths used for overlap checks and suggested preparation commands; they do not change container paths. Compose passes these from `.env` `CONFIG_DIR`, `DATA_DIR`, `STATE_DIR`, `CACHE_DIR`, `WORK_DIR`, and, with `compose.logs.yaml`, `LOG_DIR`. `IMAGE`, `PORT`, `BIND_ADDRESS`, `LOG_LEVEL`, `WORKING_DIR`, `SUPPLEMENTAL_GID` and `COMPOSE_FILE` in `.env` are Compose settings, not direct process variables; see [.env.example](../.env.example).

## Persistent files and permissions

- `STATE_DIR/apps/<id>.json`: per-app installed/active/pending release state, pins, an administrator's enable/disable choice, blocked versions, check results and failures. `STATE_DIR/history.jsonl`: update events, trimmed after exceeding 2 MiB to the last 5000 lines. `STATE_DIR/locks/updater.lock`: advisory cross-process lock; `STATE_DIR/heartbeat.json`: updater status and timestamp. `STATE_DIR/discovered/apps.json`: apps found by [`[discovery]`](#discovery) and their page metadata, with their logos (`<id>.webp|png|jpg`) beside it.
- `STATE_DIR/users.sqlite3`: SQLite accounts, password hashes, roles and linked OIDC identities; SQLite WAL operation can create `users.sqlite3-wal` and `users.sqlite3-shm`. On creation the database is set to mode `0660`; doctor rejects access by users outside its owner/group. Keep state private and persistent.
- `DATA_DIR/<release_dir>/<version>/`: immutable installed static site and `.craft-release.json` release marker. `DATA_DIR/<release_dir>/current` is the atomically swapped symlink to the active version. `DATA_DIR/.staging/` holds unpublished validated sites and temporary trash; it must share a filesystem with release directories for atomic promotion. Published release contents are made read-only; retain data to survive restarts.
- `CACHE_DIR/archives/<id>/<asset name>`: downloaded ZIPs, verified before reuse, pruned by `cache_max_size`. `CACHE_DIR/api/<owner>__<repo>.json`: cached release list with ETag for conditional GitHub API requests; separate from the archive-size limit. `CACHE_DIR/shots/<source>/<app>/<file>`: launcher screenshots (the catalogue's pictures, about 4 MB, plus those of discovered apps' pages).
- `WORK_DIR/downloads/<asset name>.<random>.part`: in-progress downloads; interrupted temporary files are cleaned at startup. `WORK_DIR` and `CACHE_DIR` need not be on the data filesystem.
- If `CRAFT_LOG_DIR` is set, `LOG_DIR/updater.log` supplements stderr; on exceeding `log_max_size` it rotates to `updater.log.1`, through `updater.log.<log_backups>` (or discards old logs if backups is zero). Enable the optional Compose mount with `compose.logs.yaml` to persist these logs.

Ordinary files and directories are created with requested modes `0666` and `0777` reduced by the process umask, unless a particular file is further restricted (notably the SQLite database and read-only published releases). Mount `CONFIG_DIR` read-only, keep secrets there readable only by the server identity, and make the data/state/cache/work directories writable by that identity. `craft-host doctor` checks config, identity, directory access, free space and secrets without changing ownership or permissions.
