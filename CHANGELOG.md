# Changelog

Versions follow [semantic versioning](https://semver.org).

## 0.15.0

- On Omarchy the System theme takes the background and accent of the desktop's theme, and follows it when the theme changes

## 0.14.1

- Importing a TeamSpeak identity no longer fails for about one identity in 256

## 0.14.0

- Game overlay on Windows: a small window above the game shows who is talking, and clicks go through it. Switch it on in the settings; games need the borderless or windowed mode
- Search: Ctrl+F finds people and channels, Ctrl+Shift+F finds messages in the open conversation, also the saved ones
- The volume set for a person is remembered on every server
- Private conversations can be closed with the x on their tab

## 0.13.0

- Chat history: messages from the channel, the server and private conversations are saved on this computer and shown again after connecting. It can be switched off or deleted in the settings
- Friends: add a person from their menu or profile, and Talkwisp tells you when they come to the server. The heart above the channel list shows who is here and where
- Talkwisp can start together with the system, minimized; choose it in the settings

## 0.12.0

- A person can be muted just for you, from their menu or profile. The program remembers it on every server, and the settings list everyone you muted
- Noise suppression for the microphone, on by default, and an optional boost for quiet speech
- Saved servers can have their own name, nickname, start channel and password, and one of them can connect when the program starts
- Screen sharing is now experimental and off by default; it can be switched on in the settings
- The microphone keeps tones above 16 kHz while the echo is being cancelled

## 0.11.1

- Text can be selected with the mouse and copied with Ctrl+C: messages, descriptions, the identity, details of people and servers, and bans
- Keyboard shortcuts inside the window work even when no text field is active

## 0.11.0

- New glass look: bright edges, depth and livelier colors behind the panels, which also show through dialogs and menus. The legacy themes stay flat
- Sliders have a pill that turns into a drop of glass while it is held
- The volume of a watched screen can be changed by dragging, and quick clicks on its bar no longer switch the full screen

## 0.10.1

- After quick clicking on the mute button others could still see you as muted and not hear you, although the program showed the microphone as on. Every change is now confirmed by the server and sent again if it was refused

## 0.10.0

- An identity exported from TeamSpeak can be imported in the settings, so you keep your groups and permissions
- Trial: sharing a screen or a window with sound, directly between Talkwisp users in one channel. Sharing needs Windows, watching should work on Linux too. It does not work in every network yet, mobile ones in particular, and the people you connect with can see your IP address
- When a server refuses a connection, the reason is written to `talkwisp.log`

## 0.9.1

- Buttons and menu items for things the server does not allow you to do are hidden; “Show everything” in the settings brings them back
- Groups: only those you may give or take away are listed, and everything updates as soon as your own groups change
- People can be dragged onto another channel, if you may move them; dragging yourself joins the channel

## 0.9.0

- Echo cancellation, on by default; it can be turned off in the settings
- Whispering to chosen people and channels, with its own hotkey; a whisper without a recipient is never sent to the channel
- Channel files: browsing folders, sending (also by dropping files on the list), downloading and deleting
- Profiles show "3.x" instead of "3.?.?" for Talkwisp users, and the Linux version introduces itself as Linux

## 0.8.1

- Fixed: changing the microphone or the speakers while connected could freeze the program
- Warnings and crashes are written to `talkwisp.log` next to the settings

## 0.8.0

The first public release. The program used to be called Szept; on Windows its settings,
identity and saved passwords are copied to the new name on the first start.

- Languages: English, Polish, German, French, Spanish and Ukrainian, following the system by default
- Windows installer, and packages for Linux
- About section with a check for updates; an installed Windows copy can update itself
- The taskbar icon follows the theme
- Short animations for people, messages, menus and notices; they can be turned off in the settings
