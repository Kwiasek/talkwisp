<div align="center">

<img src="packaging/linux/talkwisp.svg" width="96" alt="">

# Talkwisp

A light voice chat client for TeamSpeak 3 servers, written in Rust.

[Website](https://kwiasek.github.io/talkwisp/) · [Download](https://github.com/Kwiasek/talkwisp/releases/latest) · [Report a problem](https://github.com/Kwiasek/talkwisp/issues) · [Contribute](CONTRIBUTING.md)

![Main window](docs/main.png)

</div>

Talkwisp draws its own interface with [GPUI](https://gpui.rs), so there is no web browser inside.
It is an independent project, not affiliated with or endorsed by TeamSpeak Systems GmbH.

## Features

- **Voice** with voice activation, push to talk and a separate, remembered volume for every person
- **Game overlay** on Windows, showing who is talking above a game in borderless or windowed mode
- **Search** for people, channels and messages
- **Echo cancellation and noise suppression**, so that others hear you and not your speakers or your fan
- **Muting a person just for you**, remembered on every server
- **Chat history** and **friends**, with a notification when a friend comes to the server
- **Saved servers** with their own name, nickname and start channel; one can connect when the program starts
- **Whispering** to chosen people and channels, by holding a hotkey or with a switch
- **Channel files**: sending, downloading, folders and deleting
- **Chat** in the channel, on the server and in private, with clickable links
- **Screen sharing (experimental, off by default)** with sound, from Windows, to other Talkwisp users in your channel
- **Hotkeys** for talking and muting that also work in games
- **Profiles and channels**: avatars, descriptions, group icons, and icons showing which channels you can join
- **Administration**: moving, kicking, banning and unbanning, groups, channels, permissions, server settings
- **Themes**: following the system (on Omarchy also its theme's colors), light, dark, green, blue, violet, two classic ones and your own colors
- **Saved passwords** of servers and channels, encrypted with a key kept by your system
- **Languages**: English, Polski, Deutsch, Français, Español, Українська

<div align="center">

![Settings](docs/settings.png)

</div>

## Installing

Get a file from the [latest release](https://github.com/Kwiasek/talkwisp/releases/latest):

| System | File |
|---|---|
| Windows 10 and 11 | `Talkwisp-…-setup.exe`, or `…-windows-portable.zip` without installing |
| Debian, Ubuntu, Mint | `talkwisp_…_amd64.deb`, then `sudo apt install ./talkwisp_…_amd64.deb` |
| Fedora, openSUSE | `talkwisp-….x86_64.rpm`, then `sudo dnf install ./talkwisp-….x86_64.rpm` |
| Arch Linux | `makepkg -si` in [`packaging/aur`](packaging/aur) |
| Other Linux systems | `talkwisp-…-linux-x86_64.tar.gz` |

The installer is not signed, so Windows SmartScreen may warn about it. You can compare the file with
`SHA256SUMS.txt` from the release. At the bottom of the settings you can check for updates; a copy
installed on Windows can update itself.

To build it yourself, see [CONTRIBUTING.md](CONTRIBUTING.md).

## Good to know

- Echo cancellation helps with speakers, but headphones still sound best.
- To whisper, right-click people or channels and choose “Add to whisper”, then hold the whisper hotkey
  set in the settings. Without a choice the hotkey answers the last person who whispered to you.
- Talkwisp starts with its own identity, so a server sees you as a new person. To keep your groups, export
  your identity in TeamSpeak (Tools → Identities) and import the file at the bottom of the settings.
- Screen sharing is experimental and has to be switched on in the settings by both people.
  It connects computers directly, which some networks do not allow, mobile ones in particular.
- Servers tie your permissions to the file `identity.json`. Keep a copy and never send it to anyone.
  It is in `%APPDATA%\Talkwisp` on Windows and in `~/.config/talkwisp` on Linux.
- On Ubuntu 22.04 the window stays empty without a graphics card, because its software Vulkan driver is too old.
- If something goes wrong, look into `talkwisp.log` in the same folder.
- On Linux the program needs Vulkan. Hotkeys outside the window work on X11; Wayland does not let programs
  watch the keyboard, so there they work only while an X11 program has the focus. Passwords are saved only
  if the desktop has a keyring, and GNOME needs an extension to show tray icons.

## Privacy

Talkwisp connects to the servers you choose and, when you check for updates, to GitHub.
It has no telemetry.

Chat history is saved only on your computer, in the `history` folder next to the settings, and it is not
encrypted. You can switch it off or delete it in the settings.

When you share your screen or watch someone, the picture goes directly between your computers, encrypted.
The other person can then see your IP address. To find a way through routers, Talkwisp also asks public
servers of Cloudflare and Google for your address; they do not get the picture.

## License

Your choice of [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE). The protocol is handled by
[tsclientlib](https://github.com/ReSpeak/tsclientlib), under the same licenses. TeamSpeak is a trademark of
TeamSpeak Systems GmbH, used here only to say which servers the program works with.
