# Security

If you find a security problem in iwannaread, please report it privately, not
in a public issue: open the repository's **Security** tab on GitHub and choose
**Report a vulnerability**. Only the maintainer sees the report.

Please include what you found, how to reproduce it, and which version and
package you used (`iwannaread --version`). Leave out real API keys and tokens.

Examples of what counts:

- an API key or a Hugging Face token leaving the keyring, or showing up in a
  log or a file;
- the phone view answering without its token, or reachable from outside your
  home network when it shouldn't be;
- a downloaded model or file used without its SHA-256 check;
- the Local AI model server listening anywhere other than your own PC;
- anything that lets a web page, a game or another program run code through
  iwannaread.

A bug that isn't about security goes in a normal issue
([CONTRIBUTING.md](CONTRIBUTING.md#report-a-bug)).
