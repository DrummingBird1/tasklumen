## Download

| | x64 | ARM64 |
|---|---|---|
| Setup, for everybody on the PC (asks for an administrator) | `tasklumen-setup-x64.exe` | `tasklumen-setup-arm64.exe` |
| Portable: unpack and start `tasklumen.exe`, nothing is installed | `tasklumen-portable-x64.zip` | `tasklumen-portable-arm64.zip` |

Tasklumen runs on Windows 10 22H2 and Windows 11. Most PCs are x64; Settings > System > About says
which kind yours is.

**Windows will warn you.** The programs have no code signature yet, so SmartScreen says that it
does not know them. Choose *More info*, then *Run anyway*. You can check a download first:

- `SHA256SUMS.txt` has the SHA-256 of each file: `Get-FileHash tasklumen-setup-x64.exe`
- Every file was built by GitHub from this tag. With the GitHub CLI:
  `gh attestation verify tasklumen-setup-x64.exe --repo solvaris-studio/tasklumen`

There are no automatic updates yet: a new version is downloaded from the releases of this
repository. Each package has the licenses of Tasklumen and of the libraries inside it.
