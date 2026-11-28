# Deviations from Python Beancount

Python Beancount 3.2.3 is the specification. A difference listed here is deliberate and has a test; any other difference is a bug.

| # | Area | Python | adzuki | Why | Test |
|---|---|---|---|---|---|
| 1 | Include globs | Matches in directory order, which the OS does not define | Matches sorted | Entries on the same date sort by file order, so only a sorted order is reproducible | `fs::tests::glob_like_python` |
| 2 | Encrypted includes (`.gpg`, or `.asc` holding a PGP message) | Decrypted with gpg | Refused with a `LoadError`, not parsed | No subprocesses on iOS | `loader::tests::encrypted_includes_are_refused` |
| 3 | Number literals over 38 digits | Arbitrary precision | `LexerError` on the literal, then normal recovery | Literals are held in a `u128`; no real ledger comes close | `parser::tests::overlong_number_is_a_lexer_error` |
| 4 | Division by zero in an expression (`1/0`, `0/0`) | Segfaults, or leaves an exception set that later calls report as `SystemError` | `ParserSyntaxError` at the rule's line, then the recovery any failing action gets | Python's behaviour is undefined; this is what it does for every other failing action | `parser::tests::division_by_zero_is_an_error_not_a_crash` |
| 5 | User metadata named `filename` or `lineno` | Overrides the entry's own; errors already reported against that entry move to the new location, and entries sort by the user's `lineno` (or crash if it is not a number) | The entry's meta shows the user's value, but errors and sorting use the real location | Python's result depends on object aliasing and can crash | `parser::tests::user_filename_meta_does_not_move_errors`; the fuzzer leaves these keys out |
| 6 | Unbalanced `pushmeta` with a non-string value | `finalize` raises `TypeError` and the load crashes | Reported as the usual "Unbalanced metadata key" `ParserError` | A crash is not a behaviour to copy | `parser::tests::unbalanced_pushmeta_with_a_number_is_reported` |
