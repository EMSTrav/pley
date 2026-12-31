<p align="center"><img src="apps/web/public/favicon.svg" width="96" height="96" alt=""></p>

<h1 align="center">Pley</h1>

<p align="center">A self-hosted media server for movies, shows, music, audiobooks and live TV.</p>

<p align="center"><a href="docs/guide/apps.md"><img src="docs/images/platforms.svg" alt="Apps for Android TV, Samsung TV, LG TV, Roku, Kodi, Android, Windows, macOS and Linux"></a></p>

<p align="center">
<a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-F0B27A" alt="License: AGPL-3.0"></a>
<a href="https://discord.gg/wSsVdRRnT3"><img src="https://img.shields.io/badge/discord-join-5865F2?logo=discord&logoColor=white" alt="Pley's Discord"></a>
<a href="https://github.com/pley-media-server/pley/pkgs/container/pley"><img src="https://img.shields.io/badge/docker-ghcr.io-2496ED?logo=docker&logoColor=white" alt="Docker image"></a>
<a href="https://ca.unraid.net/apps/pley-0qqukvc0gs8hmc"><img src="https://img.shields.io/badge/unraid-community%20apps-F15A2C?logo=unraid&logoColor=white" alt="Pley in Unraid's Community Apps"></a>
<br>
<!-- latest releases: written by scripts/release.mjs when an app is released -->
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2026-12-30"><img src="https://img.shields.io/badge/Media%20Server-0.2.1-0284C7" alt="Media Server 0.2.1"></a>
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2026-12-29"><img src="https://img.shields.io/badge/Desktop-0.1.19-0284C7" alt="Desktop 0.1.19"></a>
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2026-12-30"><img src="https://img.shields.io/badge/Android-0.1.35-0284C7" alt="Android 0.1.35"></a>
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2026-12-29"><img src="https://img.shields.io/badge/Samsung%20(web)-0.1.29-0284C7" alt="Samsung (web) 0.1.29"></a>
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2026-12-29"><img src="https://img.shields.io/badge/Samsung-0.1.27-0284C7" alt="Samsung 0.1.27"></a>
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2026-12-29"><img src="https://img.shields.io/badge/LG-0.2.0-0284C7" alt="LG 0.2.0"></a>
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2026-12-29"><img src="https://img.shields.io/badge/Kodi-0.1.24-0284C7" alt="Kodi 0.1.24"></a>
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2026-12-29"><img src="https://img.shields.io/badge/Roku-0.1.27-0284C7" alt="Roku 0.1.27"></a>
<!-- /latest releases -->
</p>

![Pley TV and phone apps](docs/images/apps.webp)

Pley runs on your own computer or NAS, and plays your media on your TVs, phones
and computers.

## Features

- Support for Movies, TV Shows, Music and Audiobooks
- [Live TV](docs/guide/live-tv.md) from IPTV playlists, Xtream Codes and
  HDHomeRun tuners, with a guide
- Plays files as they are, or converts them on
  [NVIDIA, Intel, AMD, Apple and Rockchip chips](docs/guide/server/transcoding.md),
  with quality that follows your connection
- HDR10, HLG and Dolby Vision, tone mapping for SDR screens
- Skip Intro and Skip Credits
- Customizable [Collections](docs/guide/libraries/collections.md) (TMDB,
  hand-picked or smart) and playlists
- [Search](docs/guide/watch/home-and-search.md) by title, person, channel or
  words from the summary
- [Control playback](docs/guide/watch/casting-and-remote.md) on your other
  devices, or cast to Google Cast and AirPlay
- [Home Assistant integration](docs/guide/integrations/home-assistant.md) to see
  and control what's playing
- Plays at home without the internet, with
  [downloads](docs/guide/watch/downloads.md) for when you're away
- Profiles, PINs, two-step sign-in and
  [age limits](docs/guide/server/age-limits.md)
- Nine themes and six accents, picked per profile on each device
- Ten languages: English, French, Spanish, German, Polish, Turkish,
  Simplified and Traditional Chinese, Japanese and Korean
- [Requests](docs/guide/watch/requests.md) for movies and shows, sent to Radarr
  and Sonarr
- [Import from Plex](docs/guide/moving-from-plex.md): libraries, users and watch
  history
- Works with [Kometa](docs/guide/integrations/kometa.md),
  [Tautulli](docs/guide/integrations/tautulli.md) and
  [apps made for Jellyfin](docs/guide/apps/jellyfin-apps.md)
- No Pley account and no analytics

## Apps

[Web](docs/guide/apps/web.md), [Windows, macOS and Linux](docs/guide/apps/desktop.md),
[Android](docs/guide/apps/android.md) (phones, tablets and Android Auto),
[Android TV, Google TV and Fire TV](docs/guide/apps/android-tv.md),
[Samsung TV](docs/guide/apps/samsung.md), [LG TV](docs/guide/apps/lg.md),
[Roku](docs/guide/apps/roku.md) and [Kodi](docs/guide/apps/kodi.md). Apps for
[iPhone, iPad, Mac and Apple TV](docs/APPLE.md) and for [Xbox](docs/XBOX.md) are
in development. [Get an app](docs/guide/apps.md) helps you pick one and sign in
on a TV.

## Install

- [Docker](docs/guide/install/docker.md)
- [Unraid](docs/guide/install/unraid.md)
- [Synology](docs/guide/install/synology.md)
- [Windows](docs/guide/install/windows.md)
- [macOS](docs/guide/install/macos.md)
- [Linux](docs/guide/install/linux.md)

Then the [quick start](docs/guide/quick-start.md) covers your account, your
libraries and your first movie, and
[moving from Plex](docs/guide/moving-from-plex.md) helps if you're coming from it.

With Docker on Linux, for media in `/srv/media`:

```sh
docker run -d --name pley --restart unless-stopped --stop-timeout 30 \
  -p 7539:7539 --shm-size 2g -v /srv/pley:/config -v /srv/media:/media:ro \
  ghcr.io/pley-media-server/pley:latest
docker logs pley    # shows the link to create your account
```

Pley runs as user and group 1000, who must be able to read your media. For
others, add `-e PUID=1001 -e PGID=1001` with the numbers that `id` shows.

## Speed and size

Pley 0.2.0, measured on a Windows PC, on the computer itself. Times are the
median of three runs.

- Download for Linux, with the web app and without FFmpeg: 24 MB
- Memory a new server uses, with its transcoder: 48 MB
- Memory with 10,000 movies, just after starting: 86 to 148 MB
- The first page of 10,000 movies: 15 ms
- A search through 10,000 movies, with a typo: 12 ms

## Architecture

![Pley's architecture: the apps talk to the server, which runs the transcoder, casts to Chromecast and AirPlay devices, reads metadata sources, IPTV providers and HDHomeRun tuners, sends requests to Radarr and Sonarr, and scans your media folders](docs/images/architecture.svg)

## Docs

The [user guide](docs/guide/quick-start.md), also at
[pley.media/docs](https://pley.media/docs), has everything about running and
using Pley. For developers and packagers:

[Contributing](CONTRIBUTING.md) ·
[Development](docs/DEVELOPMENT.md) ·
[Packages](deploy/README.md) ·
[Releasing](docs/RELEASING.md) ·
[Use the API](docs/guide/develop/api.md) ·
[The API in detail](docs/API.md) ·
[Compatibility APIs](docs/COMPATIBILITY.md) ·
[Transcoder](docs/TRANSCODER.md) ·
[Quality](docs/QUALITY.md) ·
[Storage](docs/STORAGE.md) ·
[Themes](docs/THEMES.md) ·
[Security](SECURITY.md) ·
[Privacy](PRIVACY.md)

## Help

[Find your problem](docs/guide/troubleshooting.md) in the guide, open an
[issue](https://github.com/pley-media-server/pley/issues) for something broken,
or ask on [Discord](https://discord.gg/wSsVdRRnT3). Report a security problem
[privately](SECURITY.md#reporting-a-vulnerability).

## License

Pley is free software under the GNU Affero General Public License, version
3, with an additional permission for app stores ([LICENSE](LICENSE)). The
Kodi add-on is GPL-2.0-or-later. [LICENSING.md](LICENSING.md) explains both and
has the third-party notices. [CONTRIBUTING.md](CONTRIBUTING.md) and
[CLA.md](CLA.md) cover contributions and their license.
