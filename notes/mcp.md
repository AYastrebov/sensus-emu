# The MCP server: `ihu mcp`

For coding agents (Claude Code, pi, any MCP client): the emulated unit as two tools, after Cloudflare's "code
mode": the agent sends JavaScript, not a call per step. The server is `tool/src/mcp.rs`, with `tool/src/mcp.js`
for the script's side; it speaks MCP on stdio.

    claude mcp add ihu -- /path/to/ihu mcp        # Claude Code; any client: the command `ihu mcp`, on stdio

## Tools

| Tool | May call | Notes |
|---|---|---|
| `read` | the methods that change nothing | marked read-only, so a client can let it run unasked; 60 s |
| `execute` | every method | starts and stops the unit, touches, drives, runs console commands, puts apps; 10 min |

The code is the body of a function: synchronous, no modules, `return` gives the result. It has `ihu` (the methods),
`spec` (`spec.methods`: name, call, what it does) and `console.log`. A picture taken in a run comes back as an image.

    ihu.start(); ihu.tap(400, 540); ihu.sleep(2); ihu.drag(720, 700, 60, 700); return ihu.screen()
    return { d: ihu.display(), last: ihu.log({ word: "Exception", last: 5 }) }

## Methods

The list `METHODS` in `tool/src/mcp.rs` is the truth.

| Kind | Methods |
|---|---|
| read | `status` `log` `modem` `display` `screen` `output` `displayPicture` `apps` `settings` |
| change | `start` `stop` `tap` `drag` `sleep` `waitFor` `speed` `car` `consoleOpen` `console` `pick` `usbIn` `usbOut` `put` `remove` |

## Rules it keeps

- **It never widens the unit's network.** `start` takes the settings as they are and refuses when they let the unit
  out (`open`, `filtered`): that stays the user's choice, made at the command line or in the panel.
- It works on the default run folder `out/`, as `ihu run` and the panel do; `ihu mcp -o DIR` puts the server and
  every command it runs into another folder. Pictures go to `mcp/` in it.
- The code runs in QuickJS inside the server (64 MB, a time limit): no files, network or modules. It is not a
  process of its own: the only caller is the user's own agent on this PC, over stdio.
- stderr names the tool and the methods a run called, never the code.

## Tried (**PC**)

One session through the protocol: `start` (home screen up), tap, swipe to the apps view, 30 km/h, `screen` (image
returned), `display` (the unit's three screens and what plays), `apps`, `log`, `displayPicture` (image), `stop`;
`read` refused `stop`. The tool list is 2 kB.

Then with a real client (2026-12-31, the official Python MCP SDK, protocol 2025-11-25): both tools listed, `read`
marked read-only and refusing `stop`; `status`, `settings`, `apps`, `start`, `tap`, `screen` (image), `speed`, `waitFor`,
`display`, `log`, `displayPicture` (image), `stop`. Not tried through the server: `console`, `usbIn`, `put`, `pick`
(their commands work at the command line), and a coding agent as the client.
