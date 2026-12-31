# A client token only for Aside

## Goal
Aside reaches GOAT's MCP server with a client token. Today only a full-access one can act as an Aside thread. This adds a kind that
can do nothing but that.

## Decisions
1. The token alone can only list tools. Protection between programs of the same user on the same computer is limited.
2. Saved as a read-only token without scopes and with a field "kind". A GOAT that does not know the field gives it no data. A GOAT
   that finds a kind it does not know lets it sign in nowhere, shows it as unknown, and it can be revoked.
3. At sign-in (mcp/aside_connection.rs): only from a loopback address that names this computer as its host, without proxy headers and
   without an Origin. The JSON-RPC method must be on a short list: the handshake, ping, tools/list and tools/call. A method that is
   added later is refused.
4. A tool call must carry the goatTurn of a running Aside turn (call_as in mcp/aside_turn.rs), also to read. It then has the rights,
   the mode and the approvals of that thread, as with a full-access token. The host refuses this token as a caller by itself too.
5. Turn, token and the setting are checked again for each call inside a code cell. A write checks the turn and the token once more
   when it commits. This holds for full-access tokens too. An approval is not waited for inside a call: the agent calls again after
   the answer, and that call is checked as a new one.
6. Other machines and child threads go the normal way of the thread. The token is not passed on.
7. The command line lists and revokes the kind and cannot make one. Nothing makes one yet. The button in Settings will.
8. Full-access tokens work as before.

## Limits
- A plain TCP or SSH forward to the port looks like this computer.
- After an older GOAT has written the token file, the kind is lost. The token then acts for no turn, and Aside needs a new one.
- A screen or code cell that is running when the token is revoked goes on to its end or its time limit. Its next GOAT call is refused.
