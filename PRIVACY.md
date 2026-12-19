# Privacy

**Today:** the app sends nothing. It stores two files in `%LOCALAPPDATA%\Tasklumen`, or next to the
program in the portable version: the history and the settings. The history holds the numbers of the PC
and of each app, with the name of the app, and the sentences that the app showed; never file paths or
user names. The settings hold only what you chose in Settings, also the names of the apps that you
chose not to record: those apps are kept in the history only in the sum of all others. In Settings you
can turn the history off, which deletes its file, keep it for 1, 7 or 30 days, pause it, or delete the
last hour, the last day or all of it. "Save a copy" writes the history to a file you choose, and
nowhere else. Version 0.1.0-beta.1 stored nothing but what setup installs.
The settings for the update check and crash reports come in later versions.

These rules apply to every release:

- **No account, no ads, no usage statistics.**
- **What the app sees stays on your PC.** Names of processes, files and windows are never sent anywhere.
- **History** is a file in your user folder, or next to the program in the portable version. It is kept for
  30 days unless you choose otherwise, and you can turn it off or delete it.
- **Update check:** the app asks GitHub for the newest version. GitHub sees your IP address, as with any
  download. You can turn the check off.
- **Crash reports** are sent only after you agree, each time or always. They contain the version, the
  version of Windows and the place in the code, and no names of processes, files or users.

If a release ever needs something else, this file changes first and the changelog says so.
