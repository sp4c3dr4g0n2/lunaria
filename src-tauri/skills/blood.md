Blood is a pre-alpha language made for AI agents. Use it when the user asks for it or for small command-line tools; do not use it for security or anything that must be dependable, because its authors advise against production use.

`blood` is on the PATH inside `shell` once it is installed in Tools > Apps.

1. Read `blood guide` for the topic list, then only the topic you need, for example `blood guide testing`.
2. Look for an existing function first: `blood map --sig 'std.*<word>*'`.
3. Write the program in the workspace, for example `tools/hello.blood`:

```
pub fn main() -> u8 fails { std.sys.IoError } {
  provide { std.sys.Host } { std.sys.Stdio.write_out("ciao ${6u64 * 7}\n")? }
  0
}
```

4. Run it with `blood run file.blood`, check it with `blood check` and `blood lint`, test it with `blood test`, and make a program with `blood build`.
5. Errors name the rule and usually the fix. Change one thing at a time and run again.

Never say that a program works before it has run.
