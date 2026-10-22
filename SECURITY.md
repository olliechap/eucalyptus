# Security

Eucalyptus is early software and has no supported release yet; fixes land on `main`.

## Reporting a vulnerability

Please do not open a public issue for a security problem. Report it privately through GitHub's
**Report a vulnerability** button on this repository's **Security** tab. Include what is affected
(a crate, a tool, a file format), how to reproduce it, and what an attacker could do with it.

You will get an answer within a week. Once a fix is merged, the report is published as a security
advisory with credit to you unless you ask otherwise.

The areas that matter most are the ones that take input from outside the process: the network
transport (`euc_transport`), package and content loading (`euc_io`, `euc_package`,
`euc_asset_pipeline`), and the engine MCP server (`euc_engine_mcp`) and its file mailbox.
