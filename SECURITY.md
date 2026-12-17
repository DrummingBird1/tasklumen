# Security policy

## Reporting a vulnerability

Please do not open a public issue. Use the
[private form](https://github.com/solvaris-studio/tasklumen/security/advisories/new) on GitHub. Only the
maintainers can read it.

Say what is affected, how to reproduce it and what an attacker could do. You will get an answer within
14 days. Reporters are credited unless they prefer otherwise.

## Supported versions

There is no release yet. After the first one, only the newest version gets security fixes.

## What matters most

- Gaining administrator rights through the optional service, the installer, the launcher or the updater
  (all planned, none of them exists yet)
- Making Tasklumen act on a process, service or file that the user did not choose
- Installing an update that was not signed by us, or an older one
- Anything that leaves the PC although [PRIVACY.md](PRIVACY.md) says it does not

Some antivirus programs may warn about any new program that is not signed. That is not a vulnerability,
but a normal issue about it is welcome.
