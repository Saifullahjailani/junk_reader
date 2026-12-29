# Security

junk_reader is made to read files from people you don't trust. A file that makes it
misbehave is a security problem, and we want to hear about it.

## Report a problem

Please don't open a public issue. Report it privately at
https://github.com/Saifullahjailani/junk_reader/security/advisories/new (a private security advisory). Send:

- the file, or a small script that makes it
- the version of junk_reader, Python and the OS
- what happens, and what you expected

We aim to answer within a week, and will tell you when a fix is out. Tell us if you
want to be named in the release notes.

## What counts

For any input bytes, junk_reader should only give rows and issues, or raise
`junk_reader.Refused`. Errors of the system (`MemoryError`, an `OSError` such as too
many open files) pass as they are. These are security problems:

- a crash: any other exception, a hang, or the process dying (a segfault in a C
  library it calls counts too)
- memory or time that grows far beyond the size of the file, such as a small file
  that takes gigabytes of memory, or a zip bomb that is unpacked without a limit
- access to files or programs other than the one it was given, such as an archive
  member that is written to disk, a path in an archive or a dump that is followed, an
  XML entity that is expanded, or a program run other than pg_restore from an absolute
  folder of `PATH`
- rows or values that are lost without an issue

These are not:

- a file that is refused, if the message is right (see the limits in the README)
- memory that grows with `keep=` or with the rows you keep yourself
- problems in libarchive, lxml or pg_restore themselves: report those to their
  projects (tell us too if junk_reader should guard against them)

## Supported versions

Only the newest release gets fixes.
