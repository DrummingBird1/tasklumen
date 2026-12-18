# Making a release

`tasklumen-release` makes the files with which a copy of Tasklumen updates itself. It runs on the machines
that build a release and on the PC of the maintainer, does not use the network, and is never shipped.

| File | What it is | Command |
|---|---|---|
| a payload | all programs for one kind of PC and of copy, in one file | `pack` |
| `release.json` | the manifest: version, number, dates, and the size and SHA-256 of every payload | `draft` |
| `release.sig` | its signatures | `sign` |
| `tasklumen-*.pkg` | a package: manifest, signatures and one payload. A copy downloads it | `package` |

Every command reads its result back with the code of the app (`crates/update`), so a file that the app
would refuse is not written. No command replaces a file.

To run it: `cargo run -p tasklumen-release -- <command>`. `--help` explains each command.

## Keys

| Key | Signs | Its secret half |
|---|---|---|
| release key | every normal release | stays with the maintainer, encrypted. No workflow ever has it |
| recovery key | only after a key was lost or stolen | two encrypted copies in two places |

`new-key` writes the secret half to a new file, which must not be in a repository, and prints the public
half:

```text
tasklumen-release new-key release.key
tasklumen-release new-key recovery.key
```

Both public halves go into `crates/update/src/keys.rs`, the only place for them. **There are none yet.**
Until then every copy refuses every update and says so.

## One release

Two numbers give a release its place. The epoch is 1 until a key is lost or stolen. The other one, `seq`,
is one higher than in the last manifest that was signed, for whichever channel. A version such as
`1.5.0-beta.1` belongs to the beta channel, every other one to the stable channel.

On the machines that build it:

1. Build the programs with the two numbers in `TASKLUMEN_EPOCH` and `TASKLUMEN_SEQ`. Whatever changes a
   program, such as a signature of Windows, comes before step 2.
2. Pack them. Setup contains the payload of an installed copy: it is built with the absolute path of that
   file in `TASKLUMEN_PAYLOAD`.
3. Write the manifest.

```text
tasklumen-release pack x64-installed.bin programs/x64-installed
tasklumen-release pack x64-portable.bin programs/x64-portable
tasklumen-release draft release.json --version 1.4.0 --epoch 1 --seq 7 --x64-installed x64-installed.bin --x64-portable x64-portable.bin
```

ARM64 has the same two options. On the PC of the maintainer, who first checks that the files were made from
the right commit:

4. Sign the manifest.
5. Make one package for each payload, in a folder of their own. They get the names that the app asks for.
6. Check them against a package of the release before: would a copy with that one take them?

```text
tasklumen-release sign release.json release.sig --key release.key
tasklumen-release package packages release.json release.sig x64-installed.bin
tasklumen-release package packages release.json release.sig x64-portable.bin
tasklumen-release check packages --over tasklumen-1.3.0-x64-installed-1.6.pkg
```

## Where the files go

Copies ask an address that never changes. So each channel has a GitHub release of its own, with the tag
`stable` or `beta`, whose files are replaced. These two releases must not be immutable, and they are marked
as pre-releases, because a link to the latest release must not lead there.

| Order | Files | To |
|---|---|---|
| 1 | setup, portable copies and the notes | the release `v1.4.0`. The manifest has a link to it |
| 2 | the packages | the release of their own channel |
| 3 | `release.json` and `release.sig` | `beta`, and for a stable version also `stable` |

A copy that asks between the two small files refuses both and asks again later. Packages of older manifests
can go a few days later, but those that `recovery.json` names must stay.

## Every 60 days

A manifest is good for 90 days. After that every copy says that it cannot tell whether it has the newest
version. So sign the current version again in time: the same version and payloads, the next `seq`, and then
steps 3 to 6 and the last two rows above. Keep the payloads for that. Users notice nothing.

## A key is lost or stolen

| What | What to do |
|---|---|
| The release key is lost | Put a new one into `keys.rs`. Make a higher version in the next epoch, with `--epoch 2 --seq 1`, and sign it with the recovery key |
| The release key is stolen | The same, and `--revoke <public half of the stolen key>` |
| The recovery key is lost | Put a new one into `keys.rs` and make a normal release |
| The recovery key is stolen | The same at once, and tell everybody: until a copy has that release, the thief can sign anything for it |
| Both are lost | No update reaches the copies any more. They say so after 90 days at the latest, and people have to install by hand |

A release that the recovery key has signed is a stable version, and its two small files are published twice:
also as `recovery.json` and `recovery.sig`. These stay there when the next normal release comes. A copy that
does not know the new release key installs that version first and the newest one afterwards, also after 90
days.

`check` uses the keys of the source from which this tool was built. After a change of the keys, build it from
the source of an older version, to see what the copies of that version do.

## Rehearsal

Programs and this tool trust other keys if two public halves, with a blank between them, are in
`TASKLUMEN_TEST_KEYS` when they are built. Then their product is `tasklumen-test`, so they take no real
release, and no real copy takes theirs. A workflow keeps the secret halves of such keys in its secrets:

```text
tasklumen-release sign release.json release.sig --key-env TEST_RELEASE_KEY
```

This way the tool refuses a key that real copies trust.

## Not there yet

There is no workflow that does steps 1 to 3, and no single command for the maintainer that gets its files,
checks where they come from, does steps 4 to 6 and publishes. Until then people do it by hand.
