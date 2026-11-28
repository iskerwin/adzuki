# Deviations from Python Beancount

Python Beancount 3.2.3 is the specification. A difference listed here is deliberate and has a test; any other difference is a bug.

| # | Area | Python | adzuki | Why | Test |
|---|---|---|---|---|---|
| 1 | Include globs | Matches in directory order, which the OS does not define | Matches sorted | Entries on the same date sort by file order, so only a sorted order is reproducible | `fs::tests::glob_like_python` |
| 2 | Encrypted (`.gpg`) includes | Decrypted with gpg | Not supported yet: read as plain text | No subprocesses on iOS | to add in M1a: refuse with an error |
