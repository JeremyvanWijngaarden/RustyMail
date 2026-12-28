<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/banner-dark.png">
  <img alt="RustyMail: a fast, native Outlook client for Linux" src="docs/banner-light.png">
</picture>

# RustyMail

> The banner shows the planned design. People, Tasks, the Focused/Other tabs, quick reply and multiple accounts are on the [roadmap](#roadmap) and not in the app yet.

A fast, native Outlook client for Linux, written in Rust with [GPUI](https://gpui.rs).

RustyMail uses your normal Outlook Web sign-in, so it works with work and school Microsoft 365 accounts. You don't need an app registration or admin consent.

## Features

- Folders and subfolders, with unread counts
- Search
- Read mail with a clean HTML rendering, and open links in your browser
- Attachments, including a built-in PDF viewer
- New mail, reply, reply all and forward, with files attached from a file dialog or dragged onto the mail
- Archive, delete, flag, move to a folder and mark as unread
- Calendar: day, work week, week and month views of all your calendars, with a small month to jump around
- New events and Teams meetings with attendees, from the New event button or by dragging out a time in the grid
- Drag your own events to move them, drag their top or bottom bar to change the time, and hold Alt to copy
- Meeting details with attendees, a join button for Teams meetings, and accept, maybe or decline
- Edit your own events: title, time, place or Teams, attendees, description, reminder and status
- Delete events (attendees of your own meetings get a cancellation)
- Checks for new mail every 30 seconds, with a desktop notification for new inbox mail (off in Settings)
- Scroll down to load older mail; the last known lists show at once on start
- Light and dark theme, following your system
- Installs itself into your menu and updates itself from GitHub releases, with no root needed

## Roadmap

Coming next:

- People (contacts)
- Tasks
- Focused and Other inbox tabs
- Quick reply from the reading pane
- More than one account

## Install

Download `rustymail-linux-amd64` from the [latest release](https://github.com/JeremyvanWijngaarden/RustyMail/releases/latest), then:

```sh
chmod +x rustymail-linux-amd64
./rustymail-linux-amd64
```

On first start it offers to install itself to `~/.local/share/rustymail` and add a menu entry. From then on it updates itself.

**Requirements:** Linux x86_64, a working Vulkan driver (Mesa or your GPU vendor's; RustyMail draws on the GPU) and a Chromium-based browser (Google Chrome, Chromium, …). To use a browser that isn't on your `PATH`, set `RUSTYMAIL_BROWSER=/path/to/browser`.

### AppImage or Flatpak

The release also has `rustymail-x86_64.AppImage` (`chmod +x` it and run) and `rustymail-x86_64.flatpak`:

```sh
flatpak install --user rustymail-x86_64.flatpak
```

Both use the browser installed on your system; the Flatpak starts it outside its sandbox, which is why it asks for `org.freedesktop.Flatpak` access. Both update themselves from new releases: the AppImage replaces its own file, the Flatpak has your system's `flatpak` reinstall it from the new bundle.

### Build from source

On Debian or Ubuntu, install what GPUI builds against first (other distros have the same libraries under their own names):

```sh
sudo apt install libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libfontconfig1-dev libfreetype-dev
cargo build --release
./target/release/RustyMail
```

## How it works

RustyMail starts a Chromium browser with its own profile and controls it over the DevTools protocol, through a pipe rather than a network port. You sign in to Outlook once in that browser. RustyMail then talks to Outlook through that session and draws everything itself.

- Your session stays in RustyMail's own browser profile. No tokens are written anywhere else.
- No debugging port is opened, so other programs on your computer can't connect to the browser.
- Your folders and the newest 200 messages of each opened folder (sender, subject, preview; no bodies) are kept in `~/.local/share/rustymail/cache`, readable only by you, so the list shows at once on the next start.

This approach comes from [Rusty Teams](https://github.com/danieldaeschle/rusty-teams).

## Status

Early, but in daily use.

## Languages

RustyMail speaks English and Dutch, and follows your system language (`LANG`). Anything else falls back to English.

To add a language, copy `locales/en.yml` to `locales/<code>.yml` (for example `de.yml`), translate the values, and open a pull request. A test checks that every file has the same keys.

## Disclaimer

RustyMail is an unofficial project and is not affiliated with or endorsed by Microsoft. It relies on Outlook Web's internal behaviour, which can change without notice. Check your organisation's policy before you use it on a work account. Use at your own risk.

## License

[MIT](LICENSE)
