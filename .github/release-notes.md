## SquirrelDisk 2.7.1 (no-network fork)

This is [Randy420Marsh/squirreldisk](https://github.com/Randy420Marsh/squirreldisk), a modified version of [SquirrelDisk](https://github.com/adileo/squirreldisk) 2.7.0 by Adileo Barone. It is licensed under the AGPL-3.0, like the original. [NOTICE.md](https://github.com/Randy420Marsh/squirreldisk/blob/main/NOTICE.md) lists what was changed.

### New in 2.7.1

- **A new logo: a squirrel holding a hard drive.** One high-resolution drawing, and every icon size is made from it.
- **Everything from SquirrelDisk 2.7.0** that fits a no-network build, listed below. Left out: the updater, the sponsor pictures, and Apple signing, which needs the original author's certificate.
- The new "Free up space" screen also works on phones, small screens and touch, and in Finnish.

### From SquirrelDisk 2.7.0

- **Free up space.** A new tool on the home screen scans a disk or a folder and lists the caches, logs, temporary files, crash reports and build leftovers (`node_modules`, `target`, `.venv`, Xcode's DerivedData…) that apps make again, grouped by kind with their size. What is safe to remove is ticked already; what may hold something you want, like the Trash or Xcode archives, is marked "check first" and left for you to choose. Delete them, or gather them in the chart to look first; nothing goes without your confirmation, and protected places are never touched. On Windows it knows the caches and logs of more than 1,600 programs.
- **Striped where it can be cleaned.** In the chart, slices and tiles that can be cleaned are drawn with stripes, and resting the pointer on one says what it is. Turn it off in Settings with "Stripe what can be cleaned".
- **Rescan a folder.** Right-click a folder and choose "Rescan", or press ⌘R (Ctrl+R on Windows and Linux) to scan the folder on screen again, without rescanning the whole disk. Thanks paymog!
- **macOS: Full Disk Access in one step.** Before a scan, SquirrelDisk explains how to give it Full Disk Access and opens the right page of System Settings, so macOS stops asking for every protected folder. "Scan without it" works as before; the reminder shows until access is on. Thanks everm1nd!
- **A calmer home screen.** Softer colors that mean something (blue for internal disks, amber for removable ones), quiet buttons, and each disk's usage as a thin line along the bottom of its card: when a disk is nearly full, its free space turns amber. The cards to scan a folder, a server or cloud storage take half the room.
- **Full path on hover.** Rest the pointer on a slice or a tile for a moment to see its full path; a long one is shortened in the middle, keeping the file name. Thanks damjanuzelac for asking!
- Fixed: on Linux, a crash when a folder had Chinese or Korean names and the system font was a variable Noto CJK font (Fedora and others). A system font SquirrelDisk can't read is now skipped instead of closing the app. Thanks MagHz for the detailed report, and dajiaohuang and sscoob for the fix!
- Fixed: on Windows, 简 and other Simplified Chinese characters showed as empty boxes when the app was in Japanese. Thanks sscoob!
- Fixed: on Windows, some of the deletion safeguards never applied: the folders in your user folder (Documents, Desktop, Downloads, Pictures, AppData) and paths written as `\\?\C:\…` or with `..`. They are now protected however the path is written, and Windows' own folders are protected even when Windows isn't on C:. Thanks sscoob!
- Fixed: on Windows, "Scan with SquirrelDisk" in the folder menu showed an "access denied" message, and on a drive it did nothing. The menu entry is corrected by itself when SquirrelDisk starts. Thanks kiwivda for the report and the diagnosis, and sanketlakhera!
- Fixed: on Windows, "Show in file manager" opened Documents instead of showing the file, for paths with spaces or commas. Thanks Ykulvaarlck for the report and sscoob!
- Fixed: on Linux, a broken audio output could fill the disk with "audio stream error" messages. SquirrelDisk now opens the audio output only to play a sound (sounds are off by default) and closes it after 30 seconds of silence, so Bluetooth headphones are no longer held by it either. Thanks asmerovski for the report and sbellity!
- **Every letter in the app's own font.** Russian, Ukrainian, Polish, Turkish and Vietnamese no longer borrow some letters from a system font, so titles and buttons stay bold and words don't mix two fonts. Buttons on the home screen widen to fit longer words, and many Russian labels read more naturally. Thanks isaymon!
- On Windows, Task Manager and the file's Properties now show SquirrelDisk with its version, instead of `squirreldisk.exe`. Thanks kiwivda!
- The right-click menu is now as wide as its longest item, so long translations are no longer cut off. Thanks Romnet!
- SquirrelDisk now writes a short `last-launch.log` in its settings folder (graphics driver, startup errors), to help track down a blank window on some Windows PCs.

### What this fork adds

- **No network requests of its own.** There is no update check, no sponsor list, no usage reporting and no rclone download. The app only connects to a server when you start a scan over SSH, SMB or rclone. It never updates itself: new versions are on this page.
- **The interface scales with the window.** Ctrl + / Ctrl − change the size, and Ctrl 0 resets it (⌘ on macOS). Your choice is remembered.
- **Network shares.** Mounted SMB 1/2/3 and NFS shares are listed on the home screen, and an SMB share can be added as an rclone account.
- **Windows shares, built in.** Scan a share on a Windows PC, a NAS or a Samba server over SMB 1, 2 or 3, without mounting it or installing anything: type `\\nas\share` and sign in. SMB 3 encrypts everything sent, and you can require it. SMB 1 can't encrypt, and the app says so. The password is kept in memory for the session only. Deleting and the duplicate finder work on shares too (with no Trash on a share, so deleted files are gone).
- **Previews.** Pictures, text files and a frame of a video show in the side panel. Open and Show folder are one click away.
- **Find duplicates anywhere.** Compare any folder, disk, SSH server or share.
- **Finnish.** 26 languages now.
- **Safer with files you didn't make.** Programs, scripts and shortcuts found in a scan are shown in the file manager instead of being run. Secure erase can no longer be redirected through a symlink and leaves hard-linked files alone. File names from SSH scans can't add fake entries or point outside the scanned folder. [BUGS.md](https://github.com/Randy420Marsh/squirreldisk/blob/main/BUGS.md) has the details.
- Fixed: backup over SSH failed with OpenSSH 9 and later, and on names with `[` or `*`.
- **Small screens, portrait and touch.** The window can be as small as 320x320 and turned either way up, from a phone-sized screen or a Raspberry Pi HyperPixel to a monitor on its side. Narrow windows get their own arrangement of the home page, the duplicate finder and the dialogs, and lists scroll with a finger. Automated tests check every screen at those sizes on every platform.
- **The window opens in the middle of your screen** on Linux X11 with more than one monitor.
- **Easier on the GPU and battery.** The window draws only while something moves, at most 60 frames a second, and almost nothing while idle.
- **The AppImage joins the menu and the dock.** On first run it adds itself to the applications menu, follows the file when you move it, and keeps the `squirreldisk` command working after a move or an update. It has a title bar on GNOME Wayland, and programs it opens no longer get its bundled libraries.
- New packages for Ubuntu 24.04, Ubuntu 26.04, Arch Linux, 64-bit ARM Linux and the Raspberry Pi (Debian 13 trixie, arm64).

Everything else is as in upstream 2.7.0.

### Downloads
- **macOS 11 or later:** `SquirrelDisk-macOS.dmg` (Apple silicon and Intel). Open it and drag SquirrelDisk to Applications.
- **Windows 10 / 11:** `SquirrelDisk-Windows.msi` (installer) or `squirreldisk-x86_64-pc-windows-msvc.exe` (portable).
- **Linux:** `SquirrelDisk-x86_64.AppImage` (any distribution with glibc 2.35 or later), `SquirrelDisk-Ubuntu-24.04-amd64.deb`, `SquirrelDisk-Ubuntu-26.04-amd64.deb`, `SquirrelDisk-Arch-x86_64.pkg.tar.zst`, or `SquirrelDisk-Linux-x86_64.tar.gz`.
- **Linux on 64-bit ARM:** `SquirrelDisk-aarch64.AppImage`, `SquirrelDisk-Linux-aarch64.tar.gz`, or `SquirrelDisk-Debian-trixie-arm64.deb` for the Raspberry Pi (64-bit Raspberry Pi OS) and Debian 13.
- **Android 11 or later, arm64 (exploratory):** `SquirrelDisk-Android-arm64.apk`. It scans local storage and SMB shares, without SSH, cloud storage or the Trash.

`SHA256SUMS` lists the checksum of every file. Check a download with `sha256sum -c SHA256SUMS --ignore-missing`.

The builds are made by GitHub Actions from the tagged commit. They are not signed.

### First launch
**macOS:** if macOS says SquirrelDisk can't be opened, open it once, then go to **System Settings → Privacy & Security** and click **Open Anyway**. If it says the app is damaged, run this in Terminal:

```
xattr -dr com.apple.quarantine /Applications/SquirrelDisk.app
```

**Windows:** if you see "Windows protected your PC", click **More info → Run anyway**. For the portable `.exe` you can also right-click it, choose **Properties** and tick **Unblock**.

**Linux:** `chmod +x SquirrelDisk-x86_64.AppImage` and run it. Install the packages with `sudo apt install ./SquirrelDisk-Ubuntu-24.04-amd64.deb` `sudo apt install ./SquirrelDisk-Debian-trixie-arm64.deb` on a Raspberry Pi, or `sudo pacman -U SquirrelDisk-Arch-x86_64.pkg.tar.zst`.
