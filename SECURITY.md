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

## What it does not protect against

- **Programs that already run as you.** Tasklumen's window runs with your rights, like any other
  program of yours. A program that runs as you can start it, change what it does, or pretend to be it.
  When you approve one administrator request (one UAC prompt), the window may use the actions of the
  optional service until Tasklumen closes: end, pause or change the priority of processes of other
  users and of services, start and stop services, sign out sessions, switch startup entries, and read
  the details and handles of any process. Core parts of Windows and security software are always
  refused, and nothing outside this closed list is possible, such as running a program of its choice.
  So approve a request only when you have just asked Tasklumen for such an action.
- **Administrators.** Anyone with administrator rights can change Tasklumen and everything else on the
  PC.

Some antivirus programs may warn about any new program that is not signed. That is not a vulnerability,
but a normal issue about it is welcome.
